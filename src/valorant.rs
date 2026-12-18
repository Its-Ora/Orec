//! Auto-clip Valorant via l'API locale du client Riot (celle qu'utilisent VRY et les trackers).
//!
//! Pendant un match on garde tout le buffer ; à la fin, on récupère le détail du match
//! (chaque kill est horodaté) et on découpe un clip par action (les kills rapprochés
//! sont regroupés : 2K, 3K...). Rien n'est lu dans la mémoire du jeu.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use chrono::{Local, TimeZone};
use serde_json::Value;

use crate::clip::{self, ClipRequest};
use crate::config::Config;

const CLIENT_PLATFORM: &str = "ew0KCSJwbGF0Zm9ybVR5cGUiOiAiUEMiLA0KCSJwbGF0Zm9ybU9TIjogIldpbmRvd3MiLA0KCSJwbGF0Zm9ybU9TVmVyc2lvbiI6ICIxMC4wLjE5MDQyLjEuMjU2LjY0Yml0IiwNCgkicGxhdGZvcm1DaGlwc2V0IjogIlVua25vd24iDQp9";

struct Session {
    puuid: String,
    access: String,
    entitlement: String,
    region: String,
    shard: String,
    version: String,
}

fn local_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA").map(Into::into).unwrap_or_default()
}

/// Lit le lockfile du client Riot : `nom:pid:port:mot_de_passe:protocole`.
fn lockfile() -> Option<(String, String)> {
    let text = std::fs::read_to_string(
        local_dir().join(r"Riot Games\Riot Client\Config\lockfile"),
    )
    .ok()?;
    let parts: Vec<&str> = text.trim().split(':').collect();
    (parts.len() >= 5).then(|| (parts[2].to_string(), parts[3].to_string()))
}

/// Région, shard et version du client, lus dans le log du jeu.
fn region_and_version() -> Option<(String, String, String)> {
    let log = std::fs::read(local_dir().join(r"VALORANT\Saved\Logs\ShooterGame.log")).ok()?;
    let log = String::from_utf8_lossy(&log);
    let glz = regex::Regex::new(r"https://glz-([a-z0-9]+)-1\.([a-z0-9]+)\.a\.pvp\.net").ok()?;
    let c = glz.captures(&log)?;
    let ver = regex::Regex::new(r"CI server version: (\S+)").ok()?;
    let v = ver.captures(&log)?;
    Some((c[1].to_string(), c[2].to_string(), v[1].to_string()))
}

fn local_agent() -> ureq::Agent {
    // Le client Riot utilise un certificat auto-signé sur 127.0.0.1.
    let tls = native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .expect("tls");
    ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .timeout(Duration::from_secs(5))
        .build()
}

fn session(local: &ureq::Agent) -> Option<Session> {
    let (port, password) = lockfile()?;
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("riot:{password}"));
    let ent: Value = local
        .get(&format!("https://127.0.0.1:{port}/entitlements/v1/token"))
        .set("Authorization", &format!("Basic {auth}"))
        .call()
        .ok()?
        .into_json()
        .ok()?;
    let (region, shard, version) = region_and_version()?;
    Some(Session {
        puuid: ent["subject"].as_str()?.to_string(),
        access: ent["accessToken"].as_str()?.to_string(),
        entitlement: ent["token"].as_str()?.to_string(),
        region,
        shard,
        version,
    })
}

fn riot_get(agent: &ureq::Agent, s: &Session, url: &str) -> Result<Value, u16> {
    match agent
        .get(url)
        .set("Authorization", &format!("Bearer {}", s.access))
        .set("X-Riot-Entitlements-JWT", &s.entitlement)
        .set("X-Riot-ClientPlatform", CLIENT_PLATFORM)
        .set("X-Riot-ClientVersion", &s.version)
        .call()
    {
        Ok(r) => r.into_json().map_err(|_| 0),
        Err(ureq::Error::Status(code, _)) => Err(code),
        Err(_) => Err(0),
    }
}

/// ID du match en cours, ou None si le joueur n'est pas en partie.
fn current_match(agent: &ureq::Agent, s: &Session) -> Option<String> {
    let url = format!(
        "https://glz-{}-1.{}.a.pvp.net/core-game/v1/players/{}",
        s.region, s.shard, s.puuid
    );
    riot_get(agent, s, &url).ok()?["MatchID"].as_str().map(String::from)
}

/// Regroupe les kills (en ms epoch) en actions : écart < `gap` ms => même clip.
fn group_kills(mut times: Vec<i64>, gap: i64) -> Vec<Vec<i64>> {
    times.sort();
    let mut groups: Vec<Vec<i64>> = Vec::new();
    for t in times {
        match groups.last_mut() {
            Some(g) if t - *g.last().unwrap() <= gap => g.push(t),
            _ => groups.push(vec![t]),
        }
    }
    groups
}

fn clip_match(cfg: &Config, agent: &ureq::Agent, local: &ureq::Agent, match_id: &str) {
    let url_for = |s: &Session| format!("https://pd.{}.a.pvp.net/match-details/v1/matches/{match_id}", s.shard);
    // Le détail met parfois une minute à être publié.
    for _ in 0..18 {
        if let Some(s) = session(local) {
            if let Ok(d) = riot_get(agent, &s, &url_for(&s)) {
                process(cfg, &d, &s.puuid);
                return;
            }
        }
        std::thread::sleep(Duration::from_secs(10));
    }
    log::warn!("valorant : détail du match {match_id} introuvable, pas d'auto-clip");
}

fn process(cfg: &Config, d: &Value, puuid: &str) {
    let Some(start) = d["matchInfo"]["gameStartMillis"].as_i64() else {
        log::warn!("valorant : gameStartMillis absent");
        return;
    };
    let kills: Vec<i64> = d["kills"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|k| k["killer"].as_str() == Some(puuid))
                .filter_map(|k| k["gameTime"].as_i64())
                .map(|t| start + t)
                .collect()
        })
        .unwrap_or_default();
    log::info!("valorant : {} kills dans le match", kills.len());
    for g in group_kills(kills, cfg.autoclip_merge_gap as i64 * 1000) {
        let (Some(first), Some(last)) = (g.first(), g.last()) else { continue };
        let (Some(a), Some(b)) = (
            Local.timestamp_millis_opt(first - cfg.autoclip_before as i64 * 1000).single(),
            Local.timestamp_millis_opt(last + cfg.autoclip_after as i64 * 1000).single(),
        ) else {
            continue;
        };
        let name = match g.len() {
            1 => "Valorant_kill".to_string(),
            5 => "Valorant_ACE".to_string(),
            n => format!("Valorant_{n}K"),
        };
        match clip::save(cfg, &ClipRequest { start: a, end: b, name }) {
            Ok(p) => log::info!("auto-clip : {}", p.display()),
            Err(e) => log::warn!("auto-clip raté : {e:#}"),
        }
    }
}

pub fn spawn(cfg: Config, hold: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("valorant".into())
        .spawn(move || {
            let local = local_agent();
            let tls = native_tls::TlsConnector::new().expect("tls");
            let remote = ureq::AgentBuilder::new()
                .tls_connector(Arc::new(tls))
                .timeout(Duration::from_secs(10))
                .build();
            let mut in_match: Option<String> = None;
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let Some(s) = session(&local) else {
                    continue; // Valorant fermé
                };
                match (current_match(&remote, &s), in_match.clone()) {
                    (Some(id), None) => {
                        log::info!("valorant : match {id} commencé, buffer étendu");
                        hold.store(true, Ordering::Relaxed);
                        in_match = Some(id);
                    }
                    (None, Some(id)) => {
                        log::info!("valorant : match {id} terminé, découpe des kills");
                        clip_match(&cfg, &remote, &local, &id);
                        hold.store(false, Ordering::Relaxed);
                        in_match = None;
                    }
                    _ => {}
                }
            }
        })
        .expect("thread valorant");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groups() {
        let g = group_kills(vec![30_000, 1_000, 5_000, 40_500], 10_000);
        assert_eq!(g, vec![vec![1_000, 5_000], vec![30_000, 40_500]]);
    }
}
