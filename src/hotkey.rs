//! Touches de clip (Insert et Suppr par défaut) via un hook clavier bas niveau
//! qui ÉCOUTE sans bloquer : la touche garde son effet normal dans les autres
//! applis (Suppr supprime toujours), Orec déclenche juste un clip en plus.
//! C'est la même technique que le push-to-talk de Discord.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crossbeam_channel::Sender;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, HHOOK, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

struct State {
    keys: Vec<u32>,
    down: HashSet<u32>,
    tx: Sender<()>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        if let Some(st) = STATE.get() {
            let vk = (*(lparam.0 as *const KBDLLHOOKSTRUCT)).vkCode;
            let msg = wparam.0 as u32;
            if let Ok(mut s) = st.try_lock() {
                if s.keys.contains(&vk) {
                    if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                        // Ignore la répétition automatique quand la touche reste enfoncée.
                        if s.down.insert(vk) {
                            let _ = s.tx.send(());
                        }
                    } else if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                        s.down.remove(&vk);
                    }
                }
            }
        }
    }
    // On laisse toujours passer la touche.
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

pub fn spawn(keys: Vec<u32>, tx: Sender<()>) {
    std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || unsafe {
            let names: Vec<String> = keys.iter().map(|k| format!("0x{k:X}")).collect();
            let _ = STATE.set(Mutex::new(State { keys, down: HashSet::new(), tx }));
            if SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), None, 0).is_err() {
                log::error!("impossible d'installer le hook clavier");
                return;
            }
            log::info!("touches de clip : {}", names.join(", "));
            // Le hook a besoin d'une boucle de messages sur ce thread.
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {}
        })
        .expect("thread hotkey");
}
