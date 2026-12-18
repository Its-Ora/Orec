# Orec

Clipper de jeu **léger, open source et sans pub**, écrit en Rust : une alternative à Medal.

- **Replay buffer GPU** : capture d'écran et encodage sur la carte graphique (AMD AMF par défaut, NVENC/QSV possibles). L'image ne passe jamais par le CPU.
- **Clip instantané** avec **Insert** ou **Suppr** : les 30 dernières secondes, assemblées sans réencodage (quasi instantané).
- **Deux pistes audio** : le son du PC (jeu, Discord…) et ton micro, séparés pour le montage.
- **Auto-clip Valorant** via l'API locale du client Riot (comme VRY et les trackers) : à la fin du match, un clip par action **et** le round entier où elle a eu lieu. Sont gardés : les 3K et plus, les 2K rapides (< 3 s), et les clutchs gagnés (1 kill seul seulement en clutch). Rien n'est lu dans la mémoire du jeu.
- **Popup discret** en haut à droite (« Clip enregistré ») qui ne prend jamais le focus ; pour Valorant, un seul récap en fin de match.
- **Popup discret** en haut à droite (« Clip enregistré ») qui ne prend jamais le focus du jeu. Pour Valorant, un seul récap en fin de match.
- Une icône dans la barre des tâches, pas de fenêtre, pas d'Electron, pas de compte, rien n'est envoyé nulle part.

## Installation

1. Télécharge la dernière version : [**Orec-windows-x64.zip**](https://github.com/Its-Ora/Orec/releases/latest/download/Orec-windows-x64.zip) (toutes les versions : [Releases](https://github.com/Its-Ora/Orec/releases)).
2. Dézippe le dossier où tu veux (garde `ffmpeg.exe` à côté de `orec.exe`).
3. Lance `orec.exe` : l'icône violette apparaît dans la barre des tâches.

Pour le lancer au démarrage de Windows : `Win + R` → `shell:startup` → mets-y un raccourci vers `orec.exe`.

## Utilisation

| Action | Comment |
|---|---|
| Sauvegarder les 30 dernières secondes | **Insert** ou **Suppr** (petit son quand c'est fait). Les touches gardent leur effet normal ailleurs. |
| Ouvrir les clips | Icône → *Ouvrir les clips* (par défaut `Vidéos\Orec`) |
| Réglages | Icône → *Modifier la config*, puis relance Orec |
| En cas de souci | Icône → *Ouvrir les logs* (`orec.log`, `ffmpeg.log`) |

## Réglages (`%APPDATA%\Orec\config.toml`)

| Clé | Défaut | Rôle |
|---|---|---|
| `clip_seconds` | 30 | Durée sauvegardée par la touche de clip |
| `buffer_seconds` | 120 | Durée gardée en continu hors match |
| `match_buffer_minutes` | 60 | Durée max gardée pendant un match Valorant |
| `fps` | 60 | Images par seconde |
| `monitor` | 0 | Écran capturé (0 = principal) |
| `encoder` | `h264_amf` | `h264_amf`/`hevc_amf` (AMD), `h264_nvenc`/`hevc_nvenc` (NVIDIA), `h264_qsv` (Intel), `libx264` (CPU) |
| `bitrate_mbps` | 20 | Débit vidéo |
| `record_mic` | true | Piste micro séparée |
| `hotkeys` | [0x2D, 0x2E] | Touches de clip (codes Windows : `0x2D` Insert, `0x2E` Suppr, `0x77` F8…) |
| `popups` | true | Popup « Clip enregistré » en haut à droite |
| `sound_on_clip` | true | Petit son quand un clip est enregistré |
| `valorant_autoclip` | true | Auto-clip Valorant |
| `autoclip_before` / `autoclip_after` | 8 / 3 | Secondes gardées avant/après une action |
| `autoclip_merge_gap` | 10 | Kills à moins de 10 s d'écart (même round) = même clip |
| `autoclip_full_round` | true | Sauvegarder aussi le round entier de chaque action |
| `autoclip_fast_double_ms` | 3000 | Un 2K n'est gardé que si les 2 kills sont à moins de 3 s (sauf clutch) |

**Espace disque** : pendant un match Valorant, tout le match est gardé dans le buffer (`%LOCALAPPDATA%\Orec\buffer`) le temps de découper les kills, soit environ 9 Go par heure à 20 Mbit/s. Il est vidé automatiquement après. Mets-le sur un SSD.

## Fonctionnement

```
ddagrab (GPU) ─► encodeur matériel ─┐
WASAPI loopback ─► pipe ─► AAC ──────┼─► segments .ts de 2 s (buffer tournant)
WASAPI micro ────► pipe ─► AAC ──────┘
Insert/Suppr / fin de match Valorant ─► concat des segments en -c copy ─► clip .mp4
```

## Feuille de route

- [ ] Auto-clip Overwatch (pas d'API : lecture du killfeed à l'écran)
- [ ] Bibliothèque native (egui) : lecture, découpe, suppression
- [ ] Changement de résolution de sortie (ex. 1440p → 1080p)
- [ ] Paramètres sans éditer le fichier

## Licence

GPL-3.0-or-later. ffmpeg est fourni à côté sous sa propre licence (GPL).
