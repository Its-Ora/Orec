#![cfg_attr(not(test), windows_subsystem = "windows")]
//! Orec : clipper de jeu léger, open source, sans pub.

mod audio;
mod clip;
mod config;
mod hotkey;
mod logger;
mod recorder;
mod toast;
mod tray;
mod valorant;

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use chrono::{Duration, Local};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_OK;

fn main() {
    logger::init();
    // Une seule instance à la fois.
    unsafe {
        let _ = CreateMutexW(None, true, w!("Orec_single_instance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
    }
    let cfg = config::Config::load();
    log::info!("Orec {} démarre", env!("CARGO_PKG_VERSION"));
    let _ = std::fs::create_dir_all(&cfg.clips_dir);

    let hold = Arc::new(AtomicBool::new(false));
    let rec = recorder::Recorder::start(cfg.clone(), hold.clone());

    // Touches de clip -> sauvegarde des N dernières secondes.
    let (tx, rx) = crossbeam_channel::unbounded::<()>();
    hotkey::spawn(cfg.hotkeys.clone(), tx);
    {
        let cfg = cfg.clone();
        std::thread::spawn(move || {
            for () in rx {
                // Petit délai pour inclure la fin de l'action dans le segment en cours.
                std::thread::sleep(std::time::Duration::from_millis(500));
                let end = Local::now();
                let req = clip::ClipRequest {
                    start: end - Duration::seconds(cfg.clip_seconds as i64),
                    end,
                    name: "Clip".into(),
                };
                match clip::save(&cfg, &req) {
                    Ok(p) => {
                        log::info!("clip : {}", p.display());
                        if cfg.popups {
                            toast::show("Clip enregistré");
                        }
                        if cfg.sound_on_clip {
                            unsafe {
                                let _ = MessageBeep(MB_OK);
                            }
                        }
                    }
                    Err(e) => {
                        log::error!("clip raté : {e:#}");
                        if cfg.popups {
                            toast::show("Clip impossible (voir les logs)");
                        }
                    }
                }
            }
        });
    }

    if cfg.valorant_autoclip {
        valorant::spawn(cfg.clone(), hold);
    }

    tray::run(&cfg, || rec.stop());
    log::info!("Orec arrêté");
}
