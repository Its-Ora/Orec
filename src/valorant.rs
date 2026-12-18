//! Auto-clip Valorant via l'API locale du client Riot (celle qu'utilisent VRY et les trackers).
//!
//! Pendant un match on garde tout le buffer ; à la fin, on récupère le détail du match
//! (chaque kill est horodaté) et on découpe un clip par action (les kills rapprochés
//! sont regroupés : 2K, 3K...). Rien n'est lu dans la mémoire du jeu.

use std::collections::BTreeMap;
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

/// Regroupe les kills (ms epoch, round) en actions : même round et écart < `gap` ms
/// => même clip.
fn group_kills(mut kills: Vec<(i64, i64)>, gap: i64) -> Vec<Vec<(i64, i64)>> {
    kills.sort();
    let mut groups: Vec<Vec<(i64, i64)>> = Vec::new();
    for k in kills {
        match groups.last_mut() {
            Some(g) if g.last().map(|l| l.1 == k.1 && k.0 - l.0 <= gap).unwrap_or(false) => g.push(k),
            _ => groups.push(vec![k]),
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

fn save(cfg: &Config, from_ms: i64, to_ms: i64, name: String) -> bool {
    let (Some(a), Some(b)) = (
        Local.timestamp_millis_opt(from_ms).single(),
        Local.timestamp_millis_opt(to_ms).single(),
    ) else {
        return false;
    };
    match clip::save(cfg, &ClipRequest { start: a, end: b, name }) {
        Ok(p) => {
            log::info!("auto-clip : {}", p.display());
            true
        }
        Err(e) => {
            log::warn!("auto-clip raté : {e:#}");
            false
        }
    }
}

/// Début et fin (ms epoch) de chaque round, déduits des kills (temps de jeu - temps
/// dans le round) et des événements plant/defuse.
fn round_bounds(d: &Value, start: i64) -> BTreeMap<i64, (i64, i64)> {
    let mut b: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    for k in d["kills"].as_array().into_iter().flatten() {
        let (Some(r), Some(g), Some(rt)) = (k["round"].as_i64(), k["gameTime"].as_i64(), k["roundTime"].as_i64()) else {
            continue;
        };
        let e = b.entry(r).or_insert((i64::MAX, i64::MIN));
        e.0 = e.0.min(start + g - rt);
        e.1 = e.1.max(start + g);
    }
    for rr in d["roundResults"].as_array().into_iter().flatten() {
        let Some(r) = rr["roundNum"].as_i64() else { continue };
        let Some(e) = b.get_mut(&r) else { continue };
        if let Some(t) = rr["defuseRoundTime"].as_i64().filter(|t| *t > 0) {
            e.1 = e.1.max(e.0 + t);
        }
        if rr["roundResultCode"].as_str() == Some("Detonate") {
            if let Some(t) = rr["plantRoundTime"].as_i64().filter(|t| *t > 0) {
                e.1 = e.1.max(e.0 + t + 45_000);
            }
        }
    }
    // Petite marge après le dernier événement, sans déborder sur le round suivant.
    let starts: Vec<(i64, i64)> = b.iter().map(|(r, (s, _))| (*r, *s)).collect();
    for (r, (_, end)) in b.iter_mut() {
        *end += 4_000;
        if let Some((_, next)) = starts.iter().find(|(nr, _)| nr == &(r + 1)) {
            *end = (*end).min(next - 500);
        }
    }
    b
}

/// Rounds où le joueur s'est retrouvé dernier en vie de son équipe ET a gagné le round :
/// round -> (moment où le clutch commence, nombre d'ennemis encore en vie).
fn clutches(d: &Value, start: i64, puuid: &str) -> BTreeMap<i64, (i64, usize)> {
    let mut team_of: BTreeMap<String, String> = BTreeMap::new();
    for p in d["players"].as_array().into_iter().flatten() {
        if let (Some(id), Some(t)) = (p["subject"].as_str(), p["teamId"].as_str()) {
            team_of.insert(id.to_string(), t.to_string());
        }
    }
    let Some(my_team) = team_of.get(puuid).cloned() else { return BTreeMap::new() };
    let mut winners: BTreeMap<i64, String> = BTreeMap::new();
    for rr in d["roundResults"].as_array().into_iter().flatten() {
        if let (Some(r), Some(w)) = (rr["roundNum"].as_i64(), rr["winningTeam"].as_str()) {
            winners.insert(r, w.to_string());
        }
    }
    // Kills par round, dans l'ordre.
    let mut by_round: BTreeMap<i64, Vec<(i64, String)>> = BTreeMap::new();
    for k in d["kills"].as_array().into_iter().flatten() {
        if let (Some(r), Some(t), Some(v)) = (k["round"].as_i64(), k["gameTime"].as_i64(), k["victim"].as_str()) {
            by_round.entry(r).or_default().push((start + t, v.to_string()));
        }
    }
    let mut out = BTreeMap::new();
    for (r, mut kills) in by_round {
        if winners.get(&r) != Some(&my_team) {
            continue; // clutch raté = pas un clutch
        }
        kills.sort();
        let mut dead: std::collections::BTreeSet<String> = Default::default();
        for (t, victim) in kills {
            dead.insert(victim);
            let mates_alive = team_of.iter().filter(|(id, tm)| **tm == my_team && !dead.contains(*id)).count();
            let me_alive = !dead.contains(puuid);
            if me_alive && mates_alive == 1 {
                let enemies = team_of.iter().filter(|(id, tm)| **tm != my_team && !dead.contains(*id)).count();
                if enemies > 0 {
                    out.insert(r, (t, enemies));
                }
                break;
            }
        }
    }
    out
}

fn process(cfg: &Config, d: &Value, puuid: &str) {
    let Some(start) = d["matchInfo"]["gameStartMillis"].as_i64() else {
        log::warn!("valorant : gameStartMillis absent");
        return;
    };
    // (moment du kill, round) pour mes kills.
    let mine: Vec<(i64, i64)> = d["kills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|k| k["killer"].as_str() == Some(puuid))
        .filter_map(|k| Some((start + k["gameTime"].as_i64()?, k["round"].as_i64().unwrap_or(-1))))
        .collect();
    log::info!("valorant : {} kills dans le match", mine.len());
    let bounds = round_bounds(d, start);
    let clutch = clutches(d, start, puuid);
    let gap = cfg.autoclip_merge_gap as i64 * 1000;

    let mut rounds_done: BTreeMap<i64, ()> = BTreeMap::new();
    let mut saved: Vec<String> = Vec::new();
    for g in group_kills(mine, gap) {
        let (first, last) = (g[0].0, g[g.len() - 1].0);
        let round = g[0].1;
        // Clutch gagné : au moins un des kills arrive après être resté seul.
        let won_clutch = clutch.get(&round).filter(|(t, _)| last >= *t).map(|(_, n)| *n);
        let fast = last - first <= cfg.autoclip_fast_double_ms as i64;
        let keep = match g.len() {
            1 => won_clutch.is_some(),
            2 => fast || won_clutch.is_some(),
            _ => true,
        };
        if !keep {
            continue;
        }
        let mut label = match g.len() {
            1 => "kill".to_string(),
            5 => "ACE".to_string(),
            n => format!("{n}K"),
        };
        if let Some(n) = won_clutch {
            label = format!("clutch1v{n}_{label}");
        }
        let pretty = match won_clutch {
            Some(n) => format!("clutch 1v{n}"),
            None => label.clone(),
        };
        // 1) l'action : quelques secondes avant le premier kill, après le dernier.
        if save(
            cfg,
            first - cfg.autoclip_before as i64 * 1000,
            last + cfg.autoclip_after as i64 * 1000,
            format!("Valorant_{label}"),
        ) {
            saved.push(pretty);
        }
        // 2) le round entier (une seule fois par round).
        if cfg.autoclip_full_round && rounds_done.insert(round, ()).is_none() {
            if let Some((s, e)) = bounds.get(&round) {
                save(cfg, *s, *e, format!("Valorant_round{}", round + 1));
            }
        }
    }
    // Un seul popup, en fin de match (jamais pendant un round).
    if cfg.popups && !saved.is_empty() {
        let n = saved.len();
        crate::toast::show(format!(
            "{n} clip{} : {}",
            if n > 1 { "s" } else { "" },
            saved.join(", ")
        ));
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
        let g = group_kills(vec![(30_000, 1), (1_000, 0), (5_000, 0), (12_000, 1)], 10_000);
        assert_eq!(g, vec![vec![(1_000, 0), (5_000, 0)], vec![(12_000, 1)], vec![(30_000, 1)]]);
    }
}
