//! Assemble un clip à partir des segments du buffer, sans réencodage (-c copy) :
//! ça prend une fraction de seconde et ne coûte rien au GPU.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};

use crate::config::Config;
use crate::recorder::{ffmpeg_path, hidden};

#[derive(Debug, Clone)]
pub struct ClipRequest {
    pub start: DateTime<Local>,
    pub end: DateTime<Local>,
    /// Préfixe du fichier, ex. "Clip" ou "Valorant_3K".
    pub name: String,
}

fn segments(dir: &Path) -> Vec<(DateTime<Local>, PathBuf)> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let stem = p.file_stem()?.to_str()?.to_owned();
            if p.extension()?.to_str()? != "ts" {
                return None;
            }
            let naive = NaiveDateTime::parse_from_str(&stem, "%Y%m%d-%H%M%S").ok()?;
            let t = Local.from_local_datetime(&naive).earliest()?;
            Some((t, p))
        })
        .collect();
    v.sort_by_key(|(t, _)| *t);
    v
}

pub fn save(cfg: &Config, req: &ClipRequest) -> anyhow::Result<PathBuf> {
    let segs = segments(&cfg.buffer_dir);
    // Garde les segments qui chevauchent [start, end].
    let mut chosen: Vec<&(DateTime<Local>, PathBuf)> = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        let seg_end = segs.get(i + 1).map(|n| n.0).unwrap_or_else(Local::now);
        if s.0 < req.end && seg_end > req.start {
            chosen.push(s);
        }
    }
    anyhow::ensure!(!chosen.is_empty(), "aucun segment dans le buffer pour cette période");

    let first = chosen[0].0;
    let offset = (req.start - first).num_milliseconds().max(0) as f64 / 1000.0;
    let duration = (req.end - req.start.max(first)).num_milliseconds().max(1000) as f64 / 1000.0;

    std::fs::create_dir_all(&cfg.clips_dir)?;
    let list = cfg.buffer_dir.join(format!("concat-{}.txt", std::process::id()));
    let body: String = chosen
        .iter()
        .map(|(_, p)| format!("file '{}'\n", p.to_string_lossy().replace('\\', "/").replace('\'', r"'\''")))
        .collect();
    std::fs::write(&list, body)?;

    let out = cfg.clips_dir.join(format!(
        "{}_{}.mp4",
        req.name,
        req.start.format("%Y-%m-%d_%H-%M-%S")
    ));
    let mut cmd = Command::new(ffmpeg_path());
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0"]);
    cmd.args(["-ss", &format!("{offset:.3}")]);
    cmd.arg("-i").arg(&list);
    cmd.args(["-t", &format!("{duration:.3}"), "-map", "0", "-c", "copy"]);
    cmd.args(["-movflags", "+faststart", "-avoid_negative_ts", "make_zero"]);
    cmd.arg(&out);
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    hidden(&mut cmd);
    let res = cmd.output()?;
    let _ = std::fs::remove_file(&list);
    anyhow::ensure!(
        res.status.success(),
        "ffmpeg : {}",
        String::from_utf8_lossy(&res.stderr).trim()
    );
    Ok(out)
}
