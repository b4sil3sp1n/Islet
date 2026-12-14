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

Islet pour Linux transforme le haut de l'écran en surface vivante, à la manière de la Dynamic Island de l'iPhone : la musique en cours, vos notifications, des notes rapides, un minuteur, le volume, la batterie et un **agenda local avec rappels à trois niveaux d'alerte**. Une capsule compacte, **posée dans votre panneau du haut** (KDE Plasma, Waybar…), s'ouvre au survol ou au clic et se déploie sous le panneau avec une animation fluide ; le programme reste à **environ 0 % de CPU au repos** (aucune animation tant que rien ne bouge).

Ce projet est un **portage Linux, réécrit en Rust + GTK4**, de l'app macOS [**Islet** de Timothé Magnani](https://github.com/timothe25/Islet) (licence MIT). Aucun code Swift n'a été copié : seul le comportement et l'esprit de l'interface sont repris. Le périmètre est volontairement réduit (voir [Ce qui n'est pas porté](#ce-qui-nest-pas-porté)).

> *English summary: Islet for Linux is a Rust/GTK4/gtk4-layer-shell "dynamic island" for Wayland (KDE/KWin, wlroots): a compact capsule that sits inside your top panel and drops down below it. Now playing (MPRIS), notifications server, timer, quick notes, volume and battery activities, plus a local agenda with green/yellow/red alert levels and configurable reminders (per level, per event, max per day/week). Falls back to a plain undecorated window without layer-shell. MIT, based on the macOS app by Timothé Magnani. The interface is in French.*

## Aperçu

La capsule fermée occupe le panneau du haut (ici un panneau Plasma de 26 px ; la capsule est rendue à 22 px) :

![Capsule dans le panneau Plasma](docs/images/panel-capsule.png)

| Île ouverte | |
|---|---|
| ![Agenda](docs/images/open-agenda.png) | ![Formulaire d'événement](docs/images/open-agenda-form.png) |
| ![Rappel rouge](docs/images/open-alert.png) | ![Agenda, thème clair](docs/images/open-agenda-light.png) |
| ![Lecture](docs/images/open-home.png) | ![Minuteur](docs/images/open-timer.png) |
| ![Notes](docs/images/open-notes.png) | ![Notifications](docs/images/open-notifications.png) |
| ![Réglages](docs/images/open-settings.png) | ![Thème clair](docs/images/open-light.png) |

Capsule fermée : repos, lecture, minuteur, volume, batterie, notification, rappels vert / jaune / rouge.

![repos](docs/images/closed-idle.png)
![lecture](docs/images/closed-media.png)
![minuteur](docs/images/closed-timer.png)
![volume](docs/images/closed-volume.png)
![batterie](docs/images/closed-battery.png)
![notification](docs/images/closed-notification.png)
![rappel vert](docs/images/closed-reminder-green.png)
![rappel jaune](docs/images/closed-reminder-yellow.png)
![rappel rouge](docs/images/closed-reminder-red.png)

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
| **Claude** | Quand une réponse de Claude se termine île fermée : étincelle et « Claude a répondu » (teinte neutre, hors niveaux d'agenda). |
| **Rappels d'agenda** | La capsule clignote dans la couleur du niveau (vert / jaune / rouge) avec « titre · dans 10 min » ; le rouge pulse jusqu'à acquittement. |

### Île ouverte (survol ou clic)

- **Lecture** : titre, artiste, pochette, précédent / lecture-pause / suivant, curseur de volume et muet.
- **Minuteur** : préréglages de 1 à 45 min, **+1 min**, pause/reprise, annulation.
- **Notes** : notes rapides persistantes (200 maximum).
- **Notifications** : liste des 40 dernières, effaçables. Gardées en mémoire uniquement.
- **Agenda** : calendrier du mois avec pastilles de couleur par jour, liste du jour en cartes à barre colorée, ajout / modification / suppression (titre, description, date, début, fin facultative, niveau, rappels). Voir [Agenda et rappels](#agenda-et-rappels).
- **Claude** (étincelle) : discussion avec le programme `claude` (Claude Code) installé sur la machine, avec votre propre connexion. Réponse en direct dans des bulles (markdown léger : gras, italique, listes, code en ligne, blocs de code avec bouton Copier ; texte toujours échappé), bouton Arrêter, bouton « nouvelle conversation » et **liste de vos conversations Claude Code** (sessions de `~/.claude/projects`) : l'historique s'affiche et on peut la poursuivre (`--resume`). Voir [Claude](#claude).
- **Réglages** : lancement à l'ouverture de session (autostart XDG), épaisseur et décalage du panneau, avances de rappel par niveau, limites par jour / semaine, notifications de bureau ; thème clair/sombre qui suit le système.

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
| tzdata (`/usr/share/zoneinfo`) | fuseau horaire local (dates de l'agenda) ; sans lui, UTC | présent par défaut |
| `wpctl` (WirePlumber) | volume (optionnel) | Arch : `wireplumber` |
| UPower | batterie (optionnel) | Arch : `upower` |

## Wayland, KDE et X11

- **KDE Plasma (KWin) et compositeurs wlroots** (Sway, Hyprland, river…) : la capsule est une surface *layer-shell* de la couche « overlay », ancrée en haut et centrée, sans zone exclusive (elle ne déplace pas vos fenêtres) : elle passe donc **au-dessus** du panneau. Seule la capsule (ou la carte ouverte) reçoit les clics ; le reste de la surface est transparent et laisse tout passer.
- **Panneau du haut** : la hauteur de la capsule vaut l'épaisseur du panneau moins 4 px (défaut 32 px, donc 28 px) ; elle est centrée verticalement dans la bande du panneau, et la carte ouverte se déploie sous le panneau. Sous Plasma, l'épaisseur est **détectée automatiquement** en lisant (lecture seule, aucun processus lancé) `plasma-org.kde.plasma.desktop-appletsrc` et `plasmashellrc` : le premier panneau situé en haut (`location=3`) est retenu. Ordre de priorité : option `--panel-height` > variable `ISLET_PANEL_HEIGHT` > Réglages de l'île > détection > 32 px. Le décalage (`--panel-offset`, `ISLET_PANEL_OFFSET`, réglage « Décalage ») sert aux panneaux flottants (un panneau flottant détecté ajoute 8 px).
- **GNOME (Mutter)** n'implémente pas layer-shell : Islet retombe sur une fenêtre simple sans décoration. Idem sous **X11** : GTK4 ne sait pas se positionner tout seul, placez la fenêtre en haut au centre avec une règle de votre gestionnaire de fenêtres (sous KWin : « Règles de fenêtre » → position + « Garder au-dessus »).
- **Notifications sous KDE/GNOME** : le démon du bureau possède déjà le nom `org.freedesktop.Notifications`. Islet ne le lui vole jamais ; son serveur de notifications ne s'active donc que sur les environnements sans démon (Sway, Hyprland… sans mako/dunst lancé). L'onglet « Notifications » l'indique.

## Utilisation

```text
islet [--panel-height <16-96|auto>] [--panel-offset <0-64>] [--version] [--help]
```

- **Survol** du haut de l'écran ou **clic** sur la pilule : ouvre l'île ; quitter la pilule la referme.
- **Minuteur** : choisissez 1, 3, 5, 10, 15, 20, 25 ou 45 min ; `+1 min` ajoute une minute (3 h maximum).
- **Notes** : `Entrée` ou « Ajouter ». Stockage : `$XDG_DATA_HOME/islet/notes.json` (par défaut `~/.local/share/islet/notes.json`).

### Agenda et rappels

Onglet **calendrier** : choisissez un jour dans le mois (les pastilles indiquent les niveaux présents), `+` crée un événement, le crayon le modifie. Champs : titre (120 caractères), description (1000), date `AAAA-MM-JJ`, début `HH:MM`, fin facultative (`HH:MM` le même jour ou `AAAA-MM-JJ HH:MM`), niveau, rappels. Stockage : `$XDG_DATA_HOME/islet/events.json` (500 événements maximum, dates de 2000 à 2100). Les heures sont des instants absolus affichés dans le fuseau du système (changement d'heure géré ; le fuseau est relu à chaque saut d'horloge).

| Niveau | Sens | Avances par défaut | Comportement |
|---|---|---|---|
| vert | information | 10 min (1 rappel) | discret : la capsule clignote 8 s, pas d'ouverture de l'île, pas de notification de bureau |
| jaune | important | 1 h, 10 min (2) | la capsule clignote 15 s, l'île s'ouvre sur la carte (se referme seule), notification de bureau |
| rouge | critique | 1 j, 1 h, 10 min (3) | la capsule pulse **jusqu'à acquittement**, l'île s'ouvre, notification critique répétée toutes les 2 min (10 fois au plus) ; boutons **Reporter 5 min** / **Terminé** |

- Les avances se règlent **par niveau** (Réglages, ex. `1j, 1h, 10min`, `90`, `1h30`, 5 au plus, 30 j max) et **par événement** (champ « Rappels » ; `aucun` désactive).
- **Limites** (Réglages) : *rappels max. par jour* (jour local) et *par semaine* (du lundi 00:00 au lundi suivant, heure locale) ; 0 = illimité. Ce sont des plafonds sur les rappels **réellement émis** : une fois atteint, les rappels verts et jaunes suivants sont **écartés** (ni reportés ni rattrapés), les plus critiques passant en premier. Les rappels **rouges ne sont jamais retenus** par les limites (mais ils comptent dans les totaux).
- Un rappel est identifié par (événement, début, avance) et consigné dans `$XDG_DATA_HOME/islet/reminders.json` : aucun doublon après redémarrage, les compteurs jour/semaine sont reconstruits depuis ce journal, les rappels rouges non acquittés reviennent au lancement. Déplacer un événement réarme ses rappels.
- Après une **veille** ou un saut d'horloge, si plusieurs rappels d'un même événement sont dus, seul le plus proche du début est émis (les autres sont marqués « remplacés ») ; un événement terminé depuis plus de 10 min ne déclenche plus rien. Les répétitions et reports du rouge utilisent `CLOCK_BOOTTIME` (veille comprise), insensible aux changements d'heure.
- Réglages persistants : `$XDG_CONFIG_HOME/islet/config.json` (0600).

### Claude

Les conversations de claude.ai / Claude Desktop n'ont **pas d'API locale** : l'onglet Claude s'appuie donc sur **Claude Code** (`claude`), déjà installé et connecté (`claude` une fois dans un terminal). Islet ne voit, ne demande et ne stocke **aucune clé ni aucun jeton**.

- **Ce qui est lu** (lecture seule) : `~/.claude/projects/*/*.jsonl` (ou `$CLAUDE_CONFIG_DIR/projects`) pour lister les 40 sessions les plus récentes (titre, première demande, projet, date) et afficher les derniers messages (texte seul) de celle que vous ouvrez. Rien n'est exécuté ni copié ailleurs.
- **Ce qui est envoyé, et où** : Islet n'accède pas au réseau pour Claude. Votre demande est transmise au processus `claude` (entrée standard) ; c'est `claude` qui contacte Anthropic avec votre compte. Reprendre une session = `claude --resume <uuid>`.
- **Lancement** : binaire cherché dans une liste fixe (`~/.local/bin`, `~/.npm-global/bin`, `~/.bun/bin`, `/usr/local/bin`, `/usr/bin`…, jamais `$PATH`), argv fixe, sans shell, environnement réduit (HOME, LANG, XDG_*, proxys, certificats ; ni clé d'API ni jeton ne sont transmis : connectez-vous avec `claude`). Un seul processus à la fois, délai total 10 min / silence 150 s, réponse ≤ 200 000 caractères, demande ≤ 8000, processus tué à l'arrêt ou à la fermeture d'Islet.
- **Permissions** (Réglages › Claude, visible dans la puce de l'onglet) : par défaut **lecture seule** (`--permission-mode plan`, outils `Read`, `Grep`, `Glob`) ; option « modifier des fichiers » (`acceptEdits`, + `Edit`, `Write`). Jamais de commande, ni `--dangerously-skip-permissions`. `--permission-prompts none` : **pas d'interface d'autorisation** (hors périmètre) ; ce qui en demanderait une est refusé et le nombre de refus est affiché. Pas de serveurs MCP, seuls vos réglages utilisateur sont chargés (pas de hooks de projet).
- **Dossier de travail** : `$XDG_DATA_HOME/islet/claude-cwd` (0700) pour une nouvelle conversation ; pour une session reprise, son dossier d'origine s'il existe et vous appartient.

### Débogage et captures d'écran

Variables d'environnement **réservées au débogage** (sans effet si elles ne sont pas définies ; données factices, rien n'est écrit dans vos vraies notes) :

| Variable | Valeurs |
|---|---|
| `ISLET_DEBUG_OPEN` | `home`, `timer`, `notes`, `notifications`, `agenda`, `agenda-form`, `alert`, `settings`, `claude`, `claude-list`, `claude-busy`, `claude-edits`, `claude-error`, `claude-empty` : ouvre l'île sur cette page |
| `ISLET_DEBUG_CLOSED` | `idle`, `media`, `timer`, `volume`, `battery`, `notification`, `done`, `reminder-green`, `reminder-yellow`, `reminder-red`, `claude` : force un état fermé |
| `ISLET_DEBUG_THEME` | `light` ou `dark` : force le thème |
| `ISLET_CLAUDE_BIN`, `ISLET_CLAUDE_PROJECTS`, `ISLET_DEBUG_CLAUDE_SEND` | **démonstration seulement** (ignorées hors mode `ISLET_DEBUG_*`, et ignorées par la version publiée : elles n'existent qu'en développement ou avec `cargo build --release --features demo-claude`) : faux binaire `claude` (absolu), dossier de sessions factices, demande envoyée automatiquement |
| `ISLET_DEBUG_LEFT` | décalage horizontal en pixels depuis la gauche (pour ne pas recouvrir une instance réelle) |

Une instance de démonstration ne prend pas le nom D-Bus de l'instance réelle et coexiste avec elle ; l'agenda factice n'écrit que dans un dossier d'exécution et le planificateur de rappels est désactivé.

En mode démonstration le pointeur n'ouvre ni ne ferme plus l'île. Exemple : `ISLET_DEBUG_OPEN=timer ISLET_DEBUG_THEME=light ./target/release/islet`.

## Confidentialité

- **Aucune télémétrie, aucun compte, aucun service tiers.**
- Seul accès réseau d'Islet : le téléchargement **optionnel** d'une pochette quand un lecteur la publie en `https://`. L'onglet Claude n'en fait aucun : c'est le programme `claude` (votre compte) qui parle à Anthropic.
- Les notifications ne sont **jamais écrites sur le disque**.
- Seules écritures sur le disque : `notes.json`, `events.json` et `reminders.json` (vos notes, votre agenda, le journal des rappels) dans `$XDG_DATA_HOME/islet/`, `config.json` dans `$XDG_CONFIG_HOME/islet/` et, si vous l'activez, `~/.config/autostart/islet.desktop`.
- `~/.claude/projects` est **lu** (jamais écrit) pour lister les conversations ; les fichiers de configuration de Plasma sont **lus** (jamais écrits) pour détecter l'épaisseur du panneau.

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
| `notes.json` / `events.json` / `reminders.json` / `config.json` corrompus ou illisibles | jamais écrasés : déplacés en `.bak` (puis `.bak.1`…) ; éléments invalides d'un agenda lisible écartés, original conservé en `.bak` |
| Fuite des notes et de l'agenda | dossiers 0700, fichiers 0600, écriture atomique, symlinks refusés, tailles et nombres plafonnés, texte assaini (contrôles/bidi) à l'ajout **et** à la lecture |
| Inondation de rappels | limites par jour / semaine, un rappel par événement à la fois, répétitions rouges plafonnées (10), notification de bureau à arguments fixes (texte échappé) |
| Fuseau horaire | lu par `jiff` (`TZ` / `/etc/localtime`, sans base de fuseaux : UTC) ; aucun `unsafe` dans le code d'Islet (la bibliothèque `jiff` en contient en interne, features minimales, sans macro procédurale) |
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

Variables utiles : `XDG_DATA_HOME`, `XDG_CONFIG_HOME` (emplacements des données, des réglages et de l'autostart). `GDK_BACKEND=x11` force le mode fenêtre simple.

## Ce qui n'est pas porté

Par rapport à l'app macOS : calendrier système (remplacé par l'agenda local ci-dessus : ni événements récurrents, ni import/export iCal, ni synchronisation, ni événements « toute la journée »), AirPods/appareils audio, étagère de fichiers, croquis, enregistrement d'écran, intégration Claude Desktop / claude.ai (l'onglet Claude utilise Claude Code ; pas d'écran d'autorisation des actions), écran verrouillé, réponse directe aux notifications, thèmes avancés (Liquid Glass, couleurs d'accent), balayage à deux doigts. Le serveur de notifications ne gère ni actions, ni icônes, ni images, ni son.

## Dépannage

- **La capsule dépasse ou flotte mal par rapport à mon panneau** : forcez `--panel-height <px>` (et `--panel-offset <px>` pour un panneau flottant) ou réglez-les dans l'île.
- **La pilule n'apparaît pas en haut** : vérifiez `echo $XDG_SESSION_TYPE` ; sous GNOME/X11, voir la section Wayland ci-dessus.
- **Pas de volume** : `wpctl get-volume @DEFAULT_AUDIO_SINK@` doit répondre ; sinon installez WirePlumber.
- **Pas de batterie** : normal sur un PC fixe (UPower ne signale aucune batterie).
- **Pas de pochette** : seules les images PNG/JPEG ≤ 4 Mio et ≤ 4096 px sont acceptées.
- **Notifications absentes** : voir la note KDE/GNOME ci-dessus.

## Crédits et licence

- Application d'origine : [**Islet**](https://github.com/timothe25/Islet), © Timothé Magnani, licence MIT.
- Ce portage : réécriture indépendante en Rust, sous la même licence MIT (voir [LICENSE](LICENSE)).
