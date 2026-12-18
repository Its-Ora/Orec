//! Icône dans la barre des tâches avec un petit menu. Bloque le thread principal
//! (boucle de messages Windows) jusqu'à « Quitter ».

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PostQuitMessage, TranslateMessage, MSG,
};

use crate::config::{config_path, Config};

/// Icône 32x32 générée : un disque violet avec un point rouge « rec ».
fn icon() -> Icon {
    const S: i32 = 32;
    let mut rgba = Vec::with_capacity((S * S * 4) as usize);
    for y in 0..S {
        for x in 0..S {
            let (dx, dy) = (x - S / 2, y - S / 2);
            let d2 = dx * dx + dy * dy;
            let px: [u8; 4] = if d2 <= 5 * 5 {
                [235, 60, 70, 255]
            } else if d2 <= 15 * 15 {
                [130, 70, 220, 255]
            } else {
                [0, 0, 0, 0]
            };
            rgba.extend_from_slice(&px);
        }
    }
    Icon::from_rgba(rgba, S as u32, S as u32).expect("icône")
}

fn open(path: &std::path::Path) {
    let _ = std::process::Command::new("explorer").arg(path).spawn();
}

pub fn run(cfg: &Config, on_quit: impl FnOnce()) {
    let menu = Menu::new();
    let clips = MenuItem::new("Ouvrir les clips", true, None);
    let conf = MenuItem::new("Modifier la config", true, None);
    let logs = MenuItem::new("Ouvrir les logs", true, None);
    let quit = MenuItem::new("Quitter Orec", true, None);
    let _ = menu.append_items(&[
        &clips,
        &conf,
        &logs,
        &PredefinedMenuItem::separator(),
        &quit,
    ]);
    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Orec : Insert ou Suppr pour clipper")
        .with_icon(icon())
        .build()
        .expect("tray");

    let rx = MenuEvent::receiver();
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            while let Ok(ev) = rx.try_recv() {
                if ev.id == clips.id() {
                    let _ = std::fs::create_dir_all(&cfg.clips_dir);
                    open(&cfg.clips_dir);
                } else if ev.id == conf.id() {
                    let _ = std::process::Command::new("notepad").arg(config_path()).spawn();
                } else if ev.id == logs.id() {
                    open(&crate::config::app_dir());
                } else if ev.id == quit.id() {
                    PostQuitMessage(0);
                }
            }
        }
    }
    on_quit();
}
