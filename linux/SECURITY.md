# Politique de sécurité

## Signaler une vulnérabilité

Merci de **ne pas** ouvrir de ticket public pour une faille. Utilisez le
signalement privé de GitHub (« Security » > « Report a vulnerability ») sur ce
dépôt. Vous recevrez un accusé de réception sous 7 jours.

Versions prises en charge : la dernière version publiée.

## Modèle de menace

Islet tourne avec les droits de l'utilisateur, dans sa session. Les
**données non fiables** sont : tout ce qui arrive par D-Bus (métadonnées MPRIS,
notifications), les pochettes (fichiers locaux ou HTTPS), la sortie de `wpctl`
le contenu de `notes.json`, la sortie du programme `claude` et les transcriptions `~/.claude/projects/*/*.jsonl`, `events.json`, `reminders.json` et `config.json`, ainsi que les fichiers de configuration de Plasma lus pour détecter le panneau. Un autre processus de la même session est
*partiellement* dans le périmètre (il peut envoyer des métadonnées et des
notifications hostiles, pas lire la mémoire d'Islet).

Hors périmètre : un attaquant qui possède déjà le compte utilisateur, une
compromission de GTK/GLib/gdk-pixbuf/Mesa, un compositeur malveillant.

## Garde-fous implémentés

| Sujet | Mesure |
|---|---|
| Code `unsafe` | `#![forbid(unsafe_code)]` + lint `unsafe_code = "forbid"` ; aucune dépendance directe n'impose de `unsafe` à ce code |
| Sondage MPRIS | budget global de 1 s par cycle, 16 lecteurs max, appel D-Bus ≤ 1 s |
| Claude (`claude`) | binaire résolu dans une liste fixe (jamais `$PATH`), lien symbolique résolu puis chemin réel exécuté, exécutable, ni lui ni son dossier ni celui du lien inscriptibles par le groupe/autres, propriétaire utilisateur ou root ; fils chef de son groupe de processus, tué avec tout son groupe ; argv fixe sans shell ; demande sur l'entrée standard ; env en liste blanche (pas de clé d'API, jeton, `SSH_AUTH_SOCK`, `LD_*`) ; `--permission-mode plan` + outils `Read,Grep,Glob` par défaut, `acceptEdits` + `Edit,Write` en option, jamais `Bash` ni `--dangerously-skip-permissions`, `--permission-prompts none`, `--strict-mcp-config`, `--setting-sources user` ; un seul processus, délais 600 s / 150 s de silence, lignes ≤ 1 Mio lues sans mémoriser l'excédent, réponse ≤ 200 000 car., fils tué à l'arrêt ; sortie JSON analysée par un module pur (champs connus seulement, assainis) ; `--resume` seulement avec un UUID valide |
| Transcriptions Claude Code | lecture seule, liens symboliques refusés (dossiers et fichiers), ≤ 400 dossiers / 400 fichiers, 256 Kio + 128 Kio lus par fichier pour la liste, 3 Mio pour l'historique, lignes bornées, 40 sessions, texte assaini ; le dossier de travail enregistré n'est utilisé que s'il est absolu, existant et à vous ; jamais exécutées ni envoyées (sauf reprise par `claude`) |
| Rendu des réponses | markdown léger analysé en arbre ; tout texte échappé avant Pango, pas de lien cliquable, pas d'image/HTML ; entrée ≤ 128 Kio, ≤ 600 blocs, recherche de délimiteurs bornée |
| Processus externes | uniquement `wpctl` et `pactl subscribe` (événements de volume), chemins absolus dans des répertoires système (`/usr/bin`, `/usr/local/bin`…, jamais `$PATH`), argv fixe, jamais de shell, délai max 1 s, sortie bornée |
| Réseau | uniquement HTTPS pour les pochettes ; pas de redirection suivie, délai global 8 s, 4 Mio max, hôtes locaux refusés ; après résolution DNS, toute adresse loopback / privée / lien local / CGNAT / réservée (IPv4, IPv6, IPv4-mappée, NAT64, 6to4) est écartée avant connexion (anti-SSRF et DNS-rebinding) |
| Image | signature PNG/JPEG vérifiée et dimensions ≤ 4096 px **avant** décodage |
| Fichiers de pochette | `file://` absolu, sans `..`, fichier régulier ≤ 4 Mio |
| Texte non fiable | caractères de contrôle/bidi supprimés, longueurs plafonnées, balisage retiré ou échappé (Pango) |
| Notifications | en mémoire seulement, 40 maximum, texte brut, canal borné et limiteur de débit (rafale de 20, 5/s ; le surplus est abandonné) |
| Notes | dossier 0700, fichier 0600, écriture atomique, fichier illisible déplacé en `.bak` (jamais écrasé), taille et nombre bornés, symlinks refusés |
| Agenda (`events.json`) | mêmes garanties (briques communes `store.rs`) ; 500 événements, titre 120 / description 1000 caractères, fichier ≤ 1 Mio, dates 2000–2100, fin ≤ début + 1 an, ≤ 5 avances de rappel (≤ 30 j) ; chaque événement est ré-assaini à la lecture (contrôles/bidi retirés, invalides et doublons d'id écartés, original conservé en `.bak`), niveau inconnu = fichier mis en quarantaine ; identifiants jamais réutilisés |
| Journal des rappels (`reminders.json`) | mêmes garanties ; ≤ 4000 entrées, entrées hors bornes écartées ; sert d'anti-doublon et de compteur jour/semaine |
| Réglages (`config.json`) | mêmes garanties ; toutes les valeurs bornées à la lecture (épaisseur 16–96 px, décalage ≤ 64, avances, limites) |
| Rappels | planification pure et testée ; limites par jour/semaine, rappel unique par événement après une veille, répétitions rouges plafonnées ; notification de bureau : méthode `Notify` à arguments fixes (icône choisie par Islet, texte échappé) |
| Détection du panneau | lecture seule des fichiers `plasma-org.kde.plasma.desktop-appletsrc` et `plasmashellrc` (fichiers réguliers ≤ 2 Mio, pas de lien symbolique, aucun processus lancé), valeur bornée 16–96 |
| Ligne de commande / environnement | `--panel-height`, `--panel-offset`, `ISLET_PANEL_*` : entiers bornés ; toute valeur invalide est refusée (CLI) ou ignorée (environnement) |
| Autostart | `Exec=` échappé selon la spec Desktop Entry ; écriture atomique (tmp résiduel retiré, `create_new`, rename) |
| Panics | `unwrap`/`expect`/`panic` interdits en code de production (lints clippy) |
| Chaîne d'approvisionnement | `Cargo.lock` versionné, `cargo audit` et `cargo deny` en CI, flags de features minimaux |

## Limites connues

- Claude : la sécurité des actions de l'agent est celle de `claude` ; Islet restreint les outils et refuse toute invite (aucune interface d'autorisation). Une session reprise s'exécute dans son dossier d'origine (CLAUDE.md éventuel lu), sans hooks ni réglages de projet. Les clés d'API en variables d'environnement ne sont pas transmises : seule la connexion `claude` est utilisée. `ISLET_CLAUDE_BIN` (faux binaire) et `ISLET_CLAUDE_PROJECTS` ne sont honorés **qu'en mode démonstration** (`ISLET_DEBUG_*`) **et seulement dans une version de développement ou compilée avec `--features demo-claude`** (la version publiée les ignore) : il n'existe pas de variable ou de réglage de production pour changer de binaire, un environnement détourné ne peut donc pas rediriger vers un autre exécutable. Le contenu des conversations est envoyé à Anthropic par `claude`, pas par Islet.

- Le décodage final des images est fait par GdkTexture/gdk-pixbuf (code C). Le
  filtrage amont réduit la surface mais ne l'élimine pas.
- Si un proxy est configuré par l'environnement (`HTTPS_PROXY`…), la résolution
  et le filtrage d'adresses sont délégués au proxy.
- Un client D-Bus hostile peut envoyer des messages très gros (jusqu'à la limite
  du bus) : ils sont alloués avant d'être tronqués (pic mémoire transitoire).
  zbus 5 impose une limite fixe de 128 Mio par message, non configurable
  côté client ; on ne peut donc pas rejeter plus tôt. Pour la réduire, abaisser
  `<limit name="max_message_size">` dans la configuration du bus de session.
- Le minuteur et les répétitions de rappels rouges lisent `CLOCK_BOOTTIME` (veille comprise, via `rustix`, sans `unsafe`). Les alertes actives sont plafonnées (30) et 6 rappels au plus sont présentés par tour (anti-inondation de notifications). Les rappels d'agenda comparent l'horloge murale (`SystemTime`) aux dates d'événements : un réglage manuel de l'horloge peut décaler un rappel, mais jamais le répéter (journal persistant). Si `reminders.json` est perdu ou corrompu, un rappel déjà émis pour un événement encore à venir peut l'être une seconde fois.
- Le fuseau horaire est lu par la bibliothèque `jiff` (aucun `unsafe` dans Islet ; `jiff` en utilise en interne pour sa représentation compacte des fuseaux ; features minimales : `std`, `tz-system`, `tzdb-zoneinfo`, `tzdb-concatenated`) depuis `TZ` ou `/etc/localtime` ; sans base de fuseaux, UTC.
- Les instances de démonstration (`ISLET_DEBUG_*`) n'envoient pas de notifications de bureau et ne lancent pas le planificateur de rappels.
- `pactl subscribe` est tué et collecté à la fermeture normale d'Islet (arrêt de
  l'application, bouton Quitter). Après un crash/SIGKILL il se termine tout de
  même à son prochain événement (SIGPIPE).
- Avis RUSTSEC « unmaintained » tolérés explicitement (zbus_names, zvariant,
  zvariant_derive : RUSTSEC-2026-0371/0370/0372), voir `deny.toml` et
  `.cargo/audit.toml` ; revue au plus tard le 2027-03-14.
- Le serveur de notifications n'est actif que s'il obtient le nom D-Bus
  `org.freedesktop.Notifications` (jamais en volant celui d'un autre démon) ;
  tout client de la session peut alors lui écrire.
- Aucune télémétrie, aucun fichier écrit hors `notes.json`, `events.json`, `reminders.json`, `config.json` et le `.desktop` d'autostart.
