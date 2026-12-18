//! Raccourci global (F8 par défaut) via RegisterHotKey : marche même en jeu,
//! sans hook clavier ni rien qui puisse inquiéter un anti-cheat.

use crossbeam_channel::Sender;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_NOREPEAT};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

pub fn spawn(vk: u32, tx: Sender<()>) {
    std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || unsafe {
            if RegisterHotKey(HWND::default(), 1, MOD_NOREPEAT, vk).is_err() {
                log::error!("raccourci 0x{vk:X} déjà utilisé par une autre appli");
                return;
            }
            log::info!("raccourci de clip : 0x{vk:X}");
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                if msg.message == WM_HOTKEY {
                    let _ = tx.send(());
                }
            }
        })
        .expect("thread hotkey");
}
