//! Configuration d'Orec, stockée dans %APPDATA%\Orec\config.toml.
//! Le fichier est créé avec les valeurs par défaut au premier lancement.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Dossier où les clips sont enregistrés.
    pub clips_dir: PathBuf,
    /// Dossier du buffer (segments temporaires). Mets-le sur un SSD.
    pub buffer_dir: PathBuf,
    /// Durée sauvegardée par la touche de clip (secondes).
    pub clip_seconds: u32,
    /// Durée gardée en continu hors match (secondes).
    pub buffer_seconds: u32,
    /// Durée max gardée pendant un match Valorant (minutes), pour l'auto-clip de fin de match.
    pub match_buffer_minutes: u32,
    /// Images par seconde.
    pub fps: u32,
    /// Index de l'écran capturé (0 = principal).
    pub monitor: u32,
    /// Encodeur vidéo ffmpeg : h264_amf (AMD), hevc_amf, h264_nvenc, hevc_nvenc, h264_qsv, libx264.
    pub encoder: String,
    /// Débit vidéo en Mbit/s.
    pub bitrate_mbps: u32,
    /// Enregistrer le micro sur une piste séparée.
    pub record_mic: bool,
    /// Touches de clip (codes virtuels Windows). 0x2D = Insert, 0x2E = Suppr.
    /// Elles gardent leur effet normal dans les autres applis.
    pub hotkeys: Vec<u32>,
    /// Petit son quand un clip est sauvegardé.
    pub sound_on_clip: bool,
    /// Popup « Clip enregistré » en haut à droite (ne prend jamais le focus).
    pub popups: bool,
    /// Auto-clip Valorant via l'API locale Riot.
    pub valorant_autoclip: bool,
    /// Secondes gardées avant le premier kill d'une action.
    pub autoclip_before: u32,
    /// Secondes gardées après le dernier kill d'une action.
    pub autoclip_after: u32,
    /// Deux kills séparés de moins de ça sont fusionnés dans le même clip.
    pub autoclip_merge_gap: u32,
    /// En plus du clip de l'action, sauvegarder le round entier où elle a eu lieu.
    pub autoclip_full_round: bool,
    /// Un 2K n'est gardé que si les 2 kills sont espacés de moins de ça (ms), sauf clutch.
    pub autoclip_fast_double_ms: u32,
}

impl Default for Config {
    fn default() -> Self {
        let videos = std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Videos").join("Orec"))
            .unwrap_or_else(|| PathBuf::from("Orec"));
        let buffer = std::env::var_os("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("Orec").join("buffer"))
            .unwrap_or_else(|| PathBuf::from("buffer"));
        Self {
            clips_dir: videos,
            buffer_dir: buffer,
            clip_seconds: 30,
            buffer_seconds: 120,
            match_buffer_minutes: 60,
            fps: 60,
            monitor: 0,
            encoder: "h264_amf".into(),
            bitrate_mbps: 20,
            record_mic: true,
            hotkeys: vec![0x2D, 0x2E],
            sound_on_clip: true,
            popups: true,
            valorant_autoclip: true,
            autoclip_before: 8,
            autoclip_after: 3,
            autoclip_merge_gap: 10,
            autoclip_full_round: true,
            autoclip_fast_double_ms: 3000,
        }
    }
}

pub fn app_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("Orec"))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    app_dir().join("config.toml")
}

impl Config {
    /// Charge la config ; si elle n'existe pas, écrit les valeurs par défaut.
    pub fn load() -> Self {
        let path = config_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(c) => c,
                Err(e) => {
                    log::error!("config invalide ({e}), valeurs par défaut utilisées");
                    Config::default()
                }
            },
            Err(_) => {
                let c = Config::default();
                let _ = std::fs::create_dir_all(app_dir());
                if let Ok(text) = toml::to_string_pretty(&c) {
                    let _ = std::fs::write(&path, text);
                }
                c
            }
        }
    }
}
