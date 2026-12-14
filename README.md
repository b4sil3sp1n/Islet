<div align="center">

# Islet pour Linux

**Une Dynamic Island pour le haut de votre écran Linux.**
Libre, open source, native et légère.

[![Licence MIT](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024-orange?logo=rust)](Cargo.toml)
[![GTK4](https://img.shields.io/badge/GTK-4-green)](#dépendances)

[Fonctionnalités](#fonctionnalités) · [Installation](#installation) · [Utilisation](#utilisation) · [Confidentialité](#confidentialité) · [Sécurité](#sécurité) · [Compiler](#compiler-depuis-les-sources) · [Dépannage](#dépannage)

</div>

---

Islet pour Linux transforme le haut de l'écran en surface vivante, à la manière de la Dynamic Island de l'iPhone : la musique en cours, vos notifications, des notes rapides, un minuteur, le volume et la batterie. Une pilule noire compacte s'ouvre au survol ou au clic avec une animation fluide, et le programme reste à **environ 0 % de CPU au repos** (aucune animation tant que rien ne bouge).

Ce projet est un **portage Linux, réécrit en Rust + GTK4**, de l'app macOS [**Islet** de Timothé Magnani](https://github.com/timothe25/Islet) (licence MIT). Aucun code Swift n'a été copié : seul le comportement et l'esprit de l'interface sont repris. Le périmètre est volontairement réduit (voir [Ce qui n'est pas porté](#ce-qui-nest-pas-porté)).

> *English summary: Islet for Linux is a Rust/GTK4/gtk4-layer-shell "dynamic island" pill for Wayland (KDE/KWin, wlroots). Now playing (MPRIS), notifications server, timer, quick notes, volume and battery activities. Falls back to a plain undecorated window without layer-shell. MIT, based on the macOS app by Timothé Magnani. The interface is in French.*

## Aperçu

| Île ouverte | |
|---|---|
| ![Lecture](docs/images/open-home.png) | ![Minuteur](docs/images/open-timer.png) |
| ![Notes](docs/images/open-notes.png) | ![Notifications](docs/images/open-notifications.png) |
| ![Réglages](docs/images/open-settings.png) | ![Thème clair](docs/images/open-light.png) |

Pilule fermée : repos, lecture, minuteur, volume, batterie, notification.

![repos](docs/images/closed-idle.png) ![lecture](docs/images/closed-media.png) ![minuteur](docs/images/closed-timer.png) ![volume](docs/images/closed-volume.png) ![batterie](docs/images/closed-battery.png) ![notification](docs/images/closed-notification.png)

Tout est dessiné localement : icônes tracées avec Cairo (aucune dépendance au thème d'icônes), police système (Inter / Noto Sans en repli), aucune ressource réseau.

## Fonctionnalités

### Dans la pilule (île fermée)

| | |
|---|---|
| **Lecture en cours** | Pochette à gauche, égaliseur animé à droite pendant la lecture (tout lecteur MPRIS : Spotify, Firefox/Chromium, VLC, mpv, Elisa…). |
| **Minuteur** | Anneau de progression et compte à rebours ; à la fin, la pilule clignote « Terminé » et une notification de bureau est envoyée (aucun son). |
| **Volume** | HUD de 2 secondes à chaque changement de volume (PipeWire/WirePlumber, via `wpctl`). |
| **Batterie** | Animation à la mise en charge/débranchement et au passage sous 20 % (UPower). |
| **Notifications** | L'expéditeur et le message apparaissent à leur arrivée (voir la note sur KDE plus bas). |

### Île ouverte (survol ou clic)

- **Lecture** : titre, artiste, pochette, précédent / lecture-pause / suivant, curseur de volume et muet.
- **Minuteur** : préréglages de 1 à 45 min, **+1 min**, pause/reprise, annulation.
- **Notes** : notes rapides persistantes (200 maximum).
- **Notifications** : liste des 40 dernières, effaçables. Gardées en mémoire uniquement.
- **Réglages** : lancement à l'ouverture de session (autostart XDG), thème clair/sombre qui suit le système.

`Échap` referme l'île. Elle ne se referme pas tant que vous tapez une note.

## Installation

Pour l'instant, depuis les sources (voir ci-dessous), puis :

```sh
install -Dm755 target/release/islet ~/.local/bin/islet
install -Dm644 data/islet.desktop ~/.local/share/applications/islet.desktop
```

Lancez `islet`, ou activez « Lancer Islet à l'ouverture de session » dans les réglages de l'île.

## Dépendances

| Composant | Rôle | Paquets |
|---|---|---|
| GTK 4 (≥ 4.12) | interface | Arch : `gtk4` · Debian/Ubuntu : `libgtk-4-dev` · Fedora : `gtk4-devel` |
| gtk4-layer-shell (≥ 1.0) | pilule collée en haut sous Wayland | Arch : `gtk4-layer-shell` · Debian/Ubuntu : `libgtk4-layer-shell-dev` · Fedora : `gtk4-layer-shell-devel` |
| Rust ≥ 1.85, `cmake`, `pkg-config` | compilation | `rustup`, `cmake`, `pkgconf` |
| `wpctl` (WirePlumber) | volume (optionnel) | Arch : `wireplumber` |
| UPower | batterie (optionnel) | Arch : `upower` |

## Wayland, KDE et X11

- **KDE Plasma (KWin) et compositeurs wlroots** (Sway, Hyprland, river…) : la pilule est une surface *layer-shell* de la couche « overlay », ancrée en haut et centrée, sans zone exclusive (elle ne déplace pas vos fenêtres).
- **GNOME (Mutter)** n'implémente pas layer-shell : Islet retombe sur une fenêtre simple sans décoration. Idem sous **X11** : GTK4 ne sait pas se positionner tout seul, placez la fenêtre en haut au centre avec une règle de votre gestionnaire de fenêtres (sous KWin : « Règles de fenêtre » → position + « Garder au-dessus »).
- **Notifications sous KDE/GNOME** : le démon du bureau possède déjà le nom `org.freedesktop.Notifications`. Islet ne le lui vole jamais ; son serveur de notifications ne s'active donc que sur les environnements sans démon (Sway, Hyprland… sans mako/dunst lancé). L'onglet « Notifications » l'indique.

## Utilisation

- **Survol** du haut de l'écran ou **clic** sur la pilule : ouvre l'île ; quitter la pilule la referme.
- **Minuteur** : choisissez 1, 3, 5, 10, 15, 20, 25 ou 45 min ; `+1 min` ajoute une minute (3 h maximum).
- **Notes** : `Entrée` ou « Ajouter ». Stockage : `$XDG_DATA_HOME/islet/notes.json` (par défaut `~/.local/share/islet/notes.json`).

### Débogage et captures d'écran

Variables d'environnement **réservées au débogage** (sans effet si elles ne sont pas définies ; données factices, rien n'est écrit dans vos vraies notes) :

| Variable | Valeurs |
|---|---|
| `ISLET_DEBUG_OPEN` | `home`, `timer`, `notes`, `notifications`, `settings` : ouvre l'île sur cette page |
| `ISLET_DEBUG_CLOSED` | `idle`, `media`, `timer`, `volume`, `battery`, `notification`, `done` : force un état fermé |
| `ISLET_DEBUG_THEME` | `light` ou `dark` : force le thème |

En mode démonstration le pointeur n'ouvre ni ne ferme plus l'île. Exemple : `ISLET_DEBUG_OPEN=timer ISLET_DEBUG_THEME=light ./target/release/islet`.

## Confidentialité

- **Aucune télémétrie, aucun compte, aucun service tiers.**
- Seul accès réseau : le téléchargement **optionnel** d'une pochette quand un lecteur la publie en `https://` (voir le tableau ci-dessous).
- Les notifications ne sont **jamais écrites sur le disque**.
- Seules écritures sur le disque : `notes.json` (vos notes) et, si vous l'activez, `~/.config/autostart/islet.desktop`.

## Sécurité

Les métadonnées D-Bus, notifications, pochettes et fichiers sont traités comme hostiles. Détails dans [SECURITY.md](SECURITY.md).

| Menace | Mesure |
|---|---|
| Injection de balisage Pango via titres/notifications | texte brut dans les étiquettes ; balisage retiré à l'entrée ; échappement avant tout `set_markup` |
| Chaînes énormes, caractères de contrôle ou bidi | nettoyage et plafonds de longueur (titre 120, corps 300, URL 2048) |
| URL de pochette malveillante (`file:///etc/...`, `http://`, IP locales, `..`) | seules `file://` absolues sans `..` et `https://` vers des hôtes publics sont acceptées ; adresses résolues filtrées (anti-SSRF / DNS-rebinding) |
| Pochette piégée (bombe de décompression) | 4 Mio max, PNG/JPEG seulement, dimensions ≤ 4096 px vérifiées avant décodage |
| Redirections HTTP vers du non-HTTPS | aucune redirection suivie, `https_only`, délai global 8 s |
| Exécution de commandes | aucun shell ; `wpctl` / `pactl` en chemin absolu système (pas de `$PATH`), argv fixe, entrées validées (volume 0–100) |
| `notes.json` corrompu ou illisible | jamais écrasé : déplacé en `notes.json.bak` (puis `.bak.1`…) |
| Fuite des notes | dossier 0700, fichier 0600, écriture atomique, symlinks refusés |
| Inondation de notifications | canal borné, limiteur de débit, 40 en mémoire, taille d'entrée plafonnée |
| Code `unsafe` / panics | `#![forbid(unsafe_code)]`, `unwrap`/`expect`/`panic` interdits (clippy) |
| Dépendances | `Cargo.lock` versionné, `cargo audit` + `cargo deny` en CI |

## Compiler depuis les sources

```sh
git clone <ce dépôt> && cd islet-linux
cargo build --release          # binaire : target/release/islet
cargo test                     # tests unitaires (logique pure)
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo test -- --ignored        # test réseau manuel (pochette HTTPS)
```

Variables utiles : `XDG_DATA_HOME`, `XDG_CONFIG_HOME` (emplacements des notes et de l'autostart). `GDK_BACKEND=x11` force le mode fenêtre simple.

## Ce qui n'est pas porté

Par rapport à l'app macOS : calendrier, AirPods/appareils audio, étagère de fichiers, croquis, enregistrement d'écran, intégration Claude, écran verrouillé, réponse directe aux notifications, thèmes avancés (Liquid Glass, couleurs d'accent), balayage à deux doigts. Le serveur de notifications ne gère ni actions, ni icônes, ni images, ni son.

## Dépannage

- **La pilule n'apparaît pas en haut** : vérifiez `echo $XDG_SESSION_TYPE` ; sous GNOME/X11, voir la section Wayland ci-dessus.
- **Pas de volume** : `wpctl get-volume @DEFAULT_AUDIO_SINK@` doit répondre ; sinon installez WirePlumber.
- **Pas de batterie** : normal sur un PC fixe (UPower ne signale aucune batterie).
- **Pas de pochette** : seules les images PNG/JPEG ≤ 4 Mio et ≤ 4096 px sont acceptées.
- **Notifications absentes** : voir la note KDE/GNOME ci-dessus.

## Crédits et licence

- Application d'origine : [**Islet**](https://github.com/timothe25/Islet), © Timothé Magnani, licence MIT.
- Ce portage : réécriture indépendante en Rust, sous la même licence MIT (voir [LICENSE](LICENSE)).
