//! Replay buffer : ffmpeg capture l'écran sur le GPU (ddagrab, Desktop Duplication),
//! encode avec l'encodeur matériel (AMF sur AMD) et écrit des segments .ts de 2 s
//! dans le dossier buffer. Les deux pistes audio arrivent par des named pipes.
//! Un thread supprime les segments trop vieux.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::audio::{self, Source};
use crate::config::Config;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Recorder {
    child: Arc<Mutex<Option<Child>>>,
    stop: Arc<AtomicBool>,
}

/// Chemin de ffmpeg : à côté de orec.exe, sinon dans le PATH.
pub fn ffmpeg_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let local = exe.with_file_name("ffmpeg.exe");
        if local.exists() {
            return local;
        }
    }
    PathBuf::from("ffmpeg")
}

pub fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn encoder_args(cfg: &Config) -> Vec<String> {
    let b = cfg.bitrate_mbps;
    let gop = (cfg.fps / 2).max(1).to_string(); // une image clé toutes les 0,5 s : découpe précise
    let mut a: Vec<String> = Vec::new();
    if cfg.encoder == "libx264" {
        // Encodage CPU : il faut ramener l'image du GPU.
        a.extend(["-vf", "hwdownload,format=bgra"].map(String::from));
    }
    a.extend(["-c:v".into(), cfg.encoder.clone()]);
    match cfg.encoder.as_str() {
        e if e.ends_with("_amf") => a.extend(
            ["-usage", "transcoding", "-quality", "speed", "-rc", "cbr"].map(String::from),
        ),
        e if e.ends_with("_nvenc") => a.extend(["-preset", "p4", "-rc", "cbr"].map(String::from)),
        "libx264" => a.extend(["-preset", "veryfast"].map(String::from)),
        _ => {}
    }
    a.extend([
        "-b:v".into(),
        format!("{b}M"),
        "-maxrate".into(),
        format!("{b}M"),
        "-bufsize".into(),
        format!("{}M", b * 2),
        "-g".into(),
        gop,
        "-bf".into(),
        "0".into(),
    ]);
    a
}

fn spawn_ffmpeg(cfg: &Config, game_pipe: &str, mic_pipe: Option<&str>) -> anyhow::Result<Child> {
    std::fs::create_dir_all(&cfg.buffer_dir)?;
    let log = File::create(crate::config::app_dir().join("ffmpeg.log"))?;
    let mut cmd = Command::new(ffmpeg_path());
    cmd.args(["-hide_banner", "-loglevel", "warning", "-y"]);
    // Vidéo : capture GPU, horodatée à l'heure réelle pour rester calée sur l'audio.
    cmd.args(["-f", "lavfi", "-use_wallclock_as_timestamps", "1", "-thread_queue_size", "512", "-i"]);
    cmd.arg(format!(
        "ddagrab=output_idx={}:framerate={}:draw_mouse=0",
        cfg.monitor, cfg.fps
    ));
    let pcm = |cmd: &mut Command, pipe: &str| {
        cmd.args(["-f", "f32le", "-ar", "48000", "-ac", "2"]);
        cmd.args(["-use_wallclock_as_timestamps", "1", "-thread_queue_size", "1024", "-i", pipe]);
    };
    pcm(&mut cmd, game_pipe);
    if let Some(m) = mic_pipe {
        pcm(&mut cmd, m);
    }
    cmd.args(["-map", "0:v", "-map", "1:a"]);
    if mic_pipe.is_some() {
        cmd.args(["-map", "2:a"]);
    }
    cmd.args(encoder_args(cfg));
    cmd.args(["-af", "aresample=async=1000", "-c:a", "aac", "-b:a", "160k"]);
    cmd.args(["-metadata:s:a:0", "title=Jeu"]);
    if mic_pipe.is_some() {
        cmd.args(["-metadata:s:a:1", "title=Micro"]);
    }
    cmd.args([
        "-f", "segment", "-segment_time", "2", "-segment_format", "mpegts",
        "-reset_timestamps", "1", "-strftime", "1",
    ]);
    cmd.arg(cfg.buffer_dir.join("%Y%m%d-%H%M%S.ts"));
    cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::from(log));
    hidden(&mut cmd);
    Ok(cmd.spawn()?)
}

impl Recorder {
    /// Lance l'enregistrement en continu. `hold` = vrai pendant un match :
    /// on garde alors tout le match au lieu de quelques minutes.
    pub fn start(cfg: Config, hold: Arc<AtomicBool>) -> Recorder {
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));

        // Superviseur : relance ffmpeg s'il s'arrête.
        {
            let (child, stop, cfg) = (child.clone(), stop.clone(), cfg.clone());
            std::thread::spawn(move || {
                let mut run = 0u32;
                while !stop.load(Ordering::Relaxed) {
                    run += 1;
                    let audio_stop = Arc::new(AtomicBool::new(false));
                    let pid = std::process::id();
                    let started = (|| -> anyhow::Result<Child> {
                        let game = audio::spawn(Source::System, &format!("orec_game_{pid}_{run}"), audio_stop.clone())?;
                        let mic = if cfg.record_mic {
                            Some(audio::spawn(Source::Mic, &format!("orec_mic_{pid}_{run}"), audio_stop.clone())?)
                        } else {
                            None
                        };
                        spawn_ffmpeg(&cfg, &game, mic.as_deref())
                    })();
                    match started {
                        Ok(c) => {
                            log::info!("enregistrement démarré ({} {} fps, {} Mbit/s)", cfg.encoder, cfg.fps, cfg.bitrate_mbps);
                            *child.lock().unwrap() = Some(c);
                            let t0 = Instant::now();
                            loop {
                                std::thread::sleep(Duration::from_millis(500));
                                let mut g = child.lock().unwrap();
                                match g.as_mut().map(|c| c.try_wait()) {
                                    Some(Ok(None)) => continue,
                                    _ => {
                                        *g = None;
                                        break;
                                    }
                                }
                            }
                            audio_stop.store(true, Ordering::Relaxed);
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            log::warn!("ffmpeg s'est arrêté, voir ffmpeg.log ; relance");
                            // Évite de boucler trop vite si ça plante direct.
                            if t0.elapsed() < Duration::from_secs(10) {
                                std::thread::sleep(Duration::from_secs(10));
                            }
                        }
                        Err(e) => {
                            audio_stop.store(true, Ordering::Relaxed);
                            log::error!("démarrage impossible : {e:#}");
                            std::thread::sleep(Duration::from_secs(10));
                        }
                    }
                }
            });
        }

        // Nettoyage du buffer.
        {
            let (stop, cfg) = (stop.clone(), cfg.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let keep = if hold.load(Ordering::Relaxed) {
                        cfg.match_buffer_minutes as u64 * 60
                    } else {
                        cfg.buffer_seconds.max(cfg.clip_seconds) as u64 + 10
                    };
                    cleanup(&cfg.buffer_dir, Duration::from_secs(keep));
                    std::thread::sleep(Duration::from_secs(5));
                }
            });
        }

        Recorder { child, stop }
    }

    /// Arrête proprement ffmpeg (touche q) puis le tue s'il traîne.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(mut c) = self.child.lock().unwrap().take() {
            if let Some(stdin) = c.stdin.as_mut() {
                use std::io::Write;
                let _ = stdin.write_all(b"q");
            }
            for _ in 0..20 {
                if let Ok(Some(_)) = c.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = c.kill();
        }
    }
}

fn cleanup(dir: &Path, keep: Duration) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let now = SystemTime::now();
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("ts") {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .map(|age| age > keep)
            .unwrap_or(false);
        if old {
            let _ = std::fs::remove_file(p);
        }
    }
}
