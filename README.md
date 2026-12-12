<div align="center">

# Islet

**Une Dynamic Island pour l'encoche de votre Mac.**
Libre, open source, native et légère.

[![macOS 14+](https://img.shields.io/badge/macOS-14%20Sonoma%20et%20plus-black?logo=apple)](#installation)
[![Swift 6](https://img.shields.io/badge/Swift-6-F05138?logo=swift&logoColor=white)](Package.swift)
[![Licence MIT](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)
[![Dernière version](https://img.shields.io/github/v/release/timothe25/Islet?label=version)](../../releases/latest)

![L'île ouverte : lecteur de musique et calendrier](docs/images/open-home.png)

[Fonctionnalités](#fonctionnalités) · [Installation](#installation) · [Utilisation](#utilisation) · [Personnalisation](#personnalisation) · [Confidentialité](#confidentialité) · [Compiler](#compiler-depuis-les-sources) · [Dépannage](#dépannage)

</div>

---

Islet transforme l'encoche des MacBook Air et Pro en surface vivante, à la manière de la Dynamic Island de l'iPhone : la musique en cours, vos notifications (avec réponse directe), des notes et croquis rapides, Claude (qui répond et agit), un minuteur, le calendrier, le volume, la batterie, vos AirPods et une étagère de fichiers. Tout est animé avec des ressorts fluides, et l'app consomme **environ 0 % de CPU au repos**.

> *English summary: Islet is a free, open-source, native macOS app that turns the MacBook notch into a Dynamic Island: now playing, notifications with inline replies, quick notes and sketches (global shortcut), Claude in the notch (answers, reads files, searches the web, edits files and runs commands after your approval, through Claude Code and your Claude account), Claude Desktop task alerts that open the right conversation, timer, calendar, volume/battery/AirPods activities, a file shelf, and full theming (light/dark, Liquid Glass, accent colours). macOS 14+, Apple Silicon and Intel. The interface is in French.*

## Fonctionnalités

### Dans l'encoche (île fermée)

| | |
|---|---|
| ![Lecture en cours](docs/images/closed-media.png) | **Lecture en cours** : pochette à gauche, égaliseur animé à droite. Musique, Spotify, Deezer, YouTube ou SoundCloud dans le navigateur, VLC, Podcasts… Balayez à deux doigts pour changer de morceau. |
| ![Aperçu du morceau](docs/images/closed-track.png) | **Aperçu du morceau** : au changement de piste, le titre et l'artiste glissent sous la caméra. |
| ![Notification](docs/images/closed-notification.png) | **Notifications** : l'expéditeur et le message apparaissent à leur arrivée. Un clic ouvre la liste. |
| ![Appareil audio connecté](docs/images/closed-airpods.png) | **Appareil audio** : modèle 3D animé (écouteurs, casque, enceinte, Mac…) à la connexion. |
| ![Minuteur](docs/images/closed-timer.png) | **Minuteur** : anneau de progression et compte à rebours. Son et cloche à la fin. |
| ![Volume](docs/images/closed-volume.png) | **Volume, batterie, écran verrouillé** : HUD de volume, animation de recharge, cadenas qui s'ouvre au déverrouillage. |
| ![Enregistrement de l'écran](docs/images/closed-recording.png) | **Enregistrement** : point rouge et durée pendant une vidéo de l'écran. Un clic l'arrête. |
| ![Capture enregistrée](docs/images/closed-captured.png) | **Capture enregistrée** : la vignette tombe dans l'encoche, prête à être glissée vers une app. |
| ![Tâche terminée dans Claude](docs/images/closed-claude.png) | **Claude a terminé** : une tâche finie dans Claude Desktop (ou dans l'île) s'annonce avec ses derniers mots ; un clic ouvre la conversation. Les bannières de Claude sont remplacées, les suivantes s'enchaînent sans que l'île se replie. |
| ![Fichiers glissés vers l'encoche](docs/images/closed-file-drag.png) | **Étagère** : dès que vous glissez des fichiers, l'encoche vous invite à les déposer. |
| ![Claude Code demande l'autorisation d'exécuter une commande](docs/images/closed-claude-code.png) | **Claude Code** (terminal, IDE) : fin de tâche, question en attente, et demandes d'autorisation à accepter ou refuser depuis l'île. |
| ![Couleur choisie à la pipette](docs/images/closed-color.png) | **Pipette** : ⌃⌥C depuis n'importe quelle app, la couleur visée est copiée et tombe dans l'encoche. |

### Dans l'île ouverte

| Notifications | Minuteur |
|---|---|
| ![Onglet Notifications](docs/images/open-notifications.png) | ![Onglet Minuteur](docs/images/open-timer.png) |
| Cartes Liquid Glass. **Répondez directement** (Messages, WhatsApp, Slack…), ouvrez ou retirez. | Préréglages de 1 à 25 min, +1 min, pause. |

| Notes | Croquis |
|---|---|
| ![Onglet Notes : une note avec liste de cases à cocher](docs/images/open-notes-text.png) | ![Onglet Notes : un croquis](docs/images/open-notes.png) |
| Le titre se met en forme tout seul, `- ` lance une liste à puces et `[] ` une liste de cases à cocher. | Stylo à encre vivante, surligneur, formes, gomme. **Maintenez à la fin d'un trait** pour le redresser en ligne, rectangle ou ellipse. |

| Contrôles | Fichiers pour Claude |
|---|---|
| ![Onglet Contrôles : son, écran, clavier et pipette](docs/images/open-controls.png) | ![Fichiers glissés sur l'île : Étagère ou Claude](docs/images/open-drop-claude.png) |
| Son, luminosité de l'écran et du clavier en grands curseurs, pipette avec HEX, RGB, HSL et les dernières couleurs. | Glissez des fichiers sur l'encoche : à gauche l'Étagère, à droite Claude, qui les lit pour répondre à votre question. |

| Claude | Capture |
|---|---|
| ![Onglet Claude : Claude demande l'autorisation de modifier un fichier](docs/images/open-claude-agent.png) | ![Onglet Capture](docs/images/open-capture.png) |
| Claude répond, lit vos fichiers, cherche sur le web, et modifie ou exécute **après votre accord** dans l'île. | Écran, fenêtre ou zone, en photo ou en vidéo. |

- **Accueil** : lecteur complet (pochette au format réel, barre de progression déplaçable, volume) et calendrier de la semaine avec les événements du jour. Musique, Spotify, et tous les autres lecteurs : Deezer, YouTube ou SoundCloud dans le navigateur, VLC, Podcasts… Balayez à deux doigts sur le lecteur pour changer de morceau.
- **Contrôles** : son, luminosité de l'écran et du clavier en grands curseurs verticaux, et la **pipette** (aussi **⌃⌥C depuis n'importe quelle app**) : la couleur visée est copiée en HEX, RGB ou HSL, avec l'historique des dernières.
- **Notes** : prenez une note ou faites un schéma sans quitter ce que vous faites. **⌃⌥N, depuis n'importe quelle app**, ouvre l'île sur une note vierge, prête à écrire ; Échap la referme. L'île s'agrandit sur cet onglet pour laisser de la place. Les croquis : stylo dont l'épaisseur suit la vitesse du geste, surligneur, ligne, flèche, rectangle et ellipse (⇧ pour contraindre), gomme, 7 couleurs, 3 épaisseurs, annuler / rétablir (⌘Z, ⇧⌘Z). Copiez une note ou glissez-la dans une autre app : le texte tel quel, le croquis en image PNG sur fond blanc. Une note supprimée se récupère quelques secondes avec « Annuler ».
- **Étagère** : glissez des fichiers ou des dossiers sur l'encoche pour les garder sous la main, puis glissez-les ailleurs ou envoyez-les par AirDrop.
- **Claude** : demandez, ou faites faire. Claude lit vos fichiers, cherche et lit des pages web (sources en lien), et, quand vous le lui demandez, modifie des fichiers ou exécute des commandes : chaque action de ce type s'affiche d'abord dans l'île (« Refuser », « Toujours », « Autoriser »). Les étapes défilent en direct puis se replient en un résumé ; la réponse s'écrit avec un fondu. Il travaille dans le dossier choisi en haut de l'onglet (votre dossier personnel par défaut). Île fermée, l'encoche montre que Claude travaille, puis annonce la réponse ou la demande d'accord. Utilise [Claude Code](https://code.claude.com/docs) et votre compte Claude, sans clé API ; connexion possible depuis l'île.
- **Fichiers pour Claude** : glissez des fichiers sur l'encoche puis vers « Demander à Claude » (ou le trombone) : Claude les lit et vous posez la question.
- **Claude Code** (terminal, IDE) : fins de tâche annoncées, et autorisations accordées ou refusées depuis l'île. Activable dans Réglages › Notifications.
- **Claude Desktop** : quand une tâche se termine ou que Claude attend votre réponse, l'île l'annonce à la place de la bannière de Claude, avec la fin de sa réponse ; un clic ouvre la bonne conversation. Activable dans Réglages › Notifications.
- **Capture** : toutes les captures de macOS en un clic. Photo de l'écran, d'une fenêtre ou d'une zone ; vidéo de l'écran ou d'une zone. Délai (3, 5 ou 10 s, avec compte à rebours dans l'encoche), copie dans le presse-papiers, curseur, micro, clics. Pendant un enregistrement, l'encoche affiche un point rouge et la durée : un clic dessus l'arrête. La capture « tombe » ensuite dans l'encoche ; glissez sa vignette vers n'importe quelle app. Les fichiers vont dans le dossier choisi pour les captures de macOS (⇧⌘5 › Options).

## Installation

### 1. Télécharger

1. Ouvrez la page [**Releases**](../../releases/latest) et téléchargez **`Islet-x.y.z.dmg`**.
2. Ouvrez le fichier `.dmg`, puis glissez **Islet** sur le raccourci **Applications** dans la fenêtre qui apparaît.
3. Éjectez le disque « Islet » (clic droit → Éjecter).

Une version `.zip` est aussi disponible : décompressez-la et glissez **Islet.app** dans **Applications**.

### 2. Premier lancement

Islet est signé mais **pas notarisé par Apple** (cela demande un compte développeur payant). macOS bloque donc le premier lancement :

1. Ouvrez Islet une première fois : macOS affiche un avertissement, cliquez sur **OK**.
2. Ouvrez **Réglages Système → Confidentialité et sécurité**, descendez jusqu'à « Islet a été bloqué » et cliquez sur **Ouvrir quand même**.
3. Confirmez. Les lancements suivants se font normalement.

<details>
<summary>Alternative en une commande (Terminal)</summary>

```bash
xattr -dr com.apple.quarantine /Applications/Islet.app
```
Cette commande retire le marqueur « téléchargé depuis Internet ». Ne l'utilisez que pour des apps dont vous avez vérifié la provenance (voir [vérifier un téléchargement](SECURITY.md#vérifier-un-téléchargement)).
</details>

### 3. Autorisations

Islet fonctionne sans rien autoriser. Chaque fonction ne demande son autorisation qu'au moment où vous l'utilisez :

| Fonction | Autorisation macOS | Quand |
|---|---|---|
| Pochette et commandes de lecture | **Automatisation** (Musique, Spotify) | Au premier morceau |
| Calendrier | **Calendriers** | Quand vous cliquez sur « Autoriser l'accès » dans l'île |
| Notifications et réponses | **Accessibilité** | Quand vous cliquez sur « Autoriser l'accès » dans l'onglet Notifications |
| Répondre à un iMessage | **Automatisation** (Messages) | À la première réponse |
| Captures d'écran et vidéos | **Enregistrement de l'écran** | À la première capture |
| Son du micro dans une vidéo | **Micro** | Au premier enregistrement avec l'option « Micro » |

Pour lancer Islet à l'ouverture de session : **Réglages d'Islet → Général → Lancer Islet à l'ouverture de session**.

### Mises à jour

Plus besoin de réinstaller : quand une nouvelle version est publiée, Islet l'annonce dans l'encoche et affiche un bouton **Mettre à jour** dans l'île. Un clic suffit : Islet télécharge la nouvelle version, vérifie qu'elle est intacte et signée par le projet, la remplace et se relance.

Islet vérifie au lancement puis toutes les 6 heures. Réglages : **Réglages d'Islet → Général → Mises à jour** (vérification automatique, recherche manuelle).

> Depuis la version 1.0.0, installez une seule fois la 1.1.0 à la main (la 1.0.0 ne savait pas encore se mettre à jour), puis réactivez Islet dans **Accessibilité** si vous utilisez les notifications. Les versions suivantes s'installent toutes seules.

## Utilisation

| Geste | Effet |
|---|---|
| Survoler l'encoche | L'île se gonfle légèrement (retour haptique) |
| Cliquer sur l'encoche | Ouvre l'île |
| Cliquer en dehors | Ferme l'île |
| Balayer vers le bas sur l'encoche (trackpad) | Ouvre l'île |
| Balayer vers le haut sur le haut de l'île | Ferme l'île |
| Balayer à gauche / à droite sur l'encoche | Morceau suivant / précédent |
| Glisser des fichiers sur l'encoche | Les range dans l'étagère |
| **⌃⌥N** (depuis n'importe quelle app) | Ouvre une note rapide, prête à écrire. Échap ou ⌃⌥N la referme |

Les réglages s'ouvrent avec la roue dentée de l'île ou depuis l'icône d'Islet dans la barre des menus.

### Centre audio

Un clic sur l'icône d'Islet dans la barre des menus ouvre un panneau pour tout régler sans ouvrir les Réglages Système :

- **Lecture en cours** : pochette, titre, commandes.
- **Sortie** : volume, coupure du son et choix de l'appareil (haut-parleurs, AirPods, écran…).
- **Entrée** : gain et coupure du micro, choix du micro.
- **Applications** : volume propre à Musique et à Spotify, avec coupure.
- **Sons système** : volume des alertes.

Un clic droit sur l'icône affiche le menu classique (ouvrir l'île, nouvelle note, réglages, quitter).

![Centre audio de la barre des menus](docs/images/menu-bar-panel.png)

## Personnalisation

![Aperçus de thèmes : sombre, clair, Liquid Glass, compact](docs/images/themes.png)

Dans **Réglages → Apparence**, avec un aperçu en direct :

- **Thème** : sombre, clair ou automatique (suit macOS). L'île fermée reste toujours noire pour se fondre dans l'encoche.
- **Matière** : opaque ou **Liquid Glass** (macOS 26 Tahoe).
- **Couleur d'accent** : celle de la pochette en cours, ou une des 10 teintes.
- **Taille** de l'île ouverte : compacte, standard ou large.
- **Animations** : douces, standard ou vives. « Réduire les animations » de macOS est respecté.
- **Effets** : ombre portée, liseré lumineux.
- **Onglets** : ordre (glisser-déposer ou flèches) et visibilité de chaque onglet.
- **Claude** : modèle (Opus 5.5, Sonnet 5.5, Haiku 5.5), profondeur des réponses (rapides, équilibrées, approfondies) et actions (demander avant chaque action, ou modifier les fichiers sans demander).

Le raccourci des notes rapides se choisit dans **Réglages → Général → Notes** (⌃⌥N, ⌥⌘N, ⌃⌥⌘N ou aucun).

Les **activités** (musique, volume, batterie, appareil audio, rappels de calendrier, aperçu des notifications) s'activent une par une dans l'onglet **Activités**.

![Modèles 3D des appareils audio](docs/images/models-3d.png)

## Confidentialité

- **Aucune télémétrie**, aucun compte, aucune donnée envoyée. Connexions réseau : les pochettes Spotify, et GitHub pour les mises à jour (désactivable).
- **Notifications** gardées en mémoire uniquement (40 au plus), effacées à la fermeture d'Islet.
- **Claude** : les demandes sont envoyées à Anthropic via Claude Code, avec votre compte ; Islet ne stocke ni identifiants ni conversations (rien n'est enregistré sur disque, sessions non sauvegardées). Claude ne modifie rien et n'exécute aucune commande qui change quelque chose sans votre accord dans l'île (sauf si vous l'autorisez dans les réglages).
- **Claude Desktop** : Islet lit localement, à la demande, les sessions que Claude Desktop enregistre sur ce Mac (titre, dossier, compteur de tâches) et la dernière réponse de la session terminée, pour l'aperçu ; rien n'est copié ni envoyé.
- **Notes** enregistrées sur ce Mac uniquement (`~/Library/Application Support/Islet/Notes.json`, lisible par vous seul). Le raccourci global ne demande aucune autorisation : Islet ne voit aucune autre frappe.
- **Code signé** avec le Hardened Runtime. Scripts AppleScript constants, sans injection possible.
- **Mises à jour vérifiées** : empreinte SHA-256 et signature du projet contrôlées avant toute installation.

Tous les détails (et pourquoi l'App Sandbox n'est pas utilisé) : [SECURITY.md](SECURITY.md).

## Compiler depuis les sources

Seuls les **Command Line Tools** sont nécessaires, pas Xcode :

```bash
xcode-select --install                      # une seule fois
git clone https://github.com/timothe25/Islet.git
cd Islet
./scripts/build.sh                          # → build/Islet.app
open build/Islet.app
```

| Script | Rôle |
|---|---|
| `scripts/build.sh` | Compile en release, assemble le bundle et le signe (Hardened Runtime). |
| `scripts/setup-signing.sh` | **Recommandé pour développer.** Crée un certificat local pour que les autorisations macOS (Accessibilité…) survivent aux recompilations. |
| `scripts/package.sh` | Produit les fichiers d'une release : le `.dmg` d'installation et le `.zip`, avec leur SHA-256 (notarisation possible avec un Developer ID). |
| `scripts/make-dmg.sh` | Crée le `.dmg` seul, avec sa fenêtre d'installation (fond, raccourci Applications, icône de volume). |
| `scripts/make-icon.swift` | Génère l'icône de l'app. |

Outils de développement (builds debug) :

```bash
swift run Islet --snapshot /tmp/shots       # chaque état de l'île en PNG
swift run Islet --readme-shots docs/images  # les captures de ce README
# Onglet Notes dans la vraie app (frappe, cases, tracés, gomme, persistance),
# sans toucher à vos notes, depuis un terminal autorisé à enregistrer l'écran :
CONFIG=debug ./scripts/build.sh
build/Islet.app/Contents/MacOS/Islet --notes-selftest /tmp/notes-test
# Claude : cartes dans l'encoche, puis de vraies demandes avec votre compte (Haiku) dans
# un dossier jetable : lire un fichier, en créer un (accord donné par le test), le web.
build/Islet.app/Contents/MacOS/Islet --claude-selftest /tmp/claude-test
# Claude Desktop, sur une copie factice de ses sessions (jamais les vraies) :
mkdir -p /tmp/cd/support/claude-code-sessions/a/b /tmp/cd/projects
ISLET_CLAUDE_SUPPORT=/tmp/cd/support ISLET_CLAUDE_PROJECTS=/tmp/cd/projects \
  build/Islet.app/Contents/MacOS/Islet --claude-selftest /tmp/claude-test --desktop-only
```

### Architecture

```
Sources/Islet/
├── App/        Point d'entrée, préférences, thème, NotchViewModel (états, tailles, chorégraphie)
├── Window/     Panneau non activant, placement sur l'encoche, gestes, SkyLight (écran verrouillé)
├── Services/   Lecture, volume (CoreAudio), batterie (IOKit), calendrier (EventKit),
│               notifications (Accessibilité), minuteur, verrouillage, étagère,
│               notes (fichier local), raccourci global (Carbon), Claude (Claude Code)
└── Views/      Forme de l'île, vues fermée et ouverte, lecteur, calendrier, notifications,
                minuteur, notes (TextKit, canevas Core Animation), étagère,
                modèles 3D (SceneKit), réglages
```

**Sobriété** : tout fonctionne par événements (notifications distribuées, listeners CoreAudio, IOKit, EventKit, observateur d'Accessibilité, zone de suivi de la souris). L'égaliseur tourne en Core Animation, chaque trait d'un croquis est une couche Core Animation (pendant un tracé, seul le trait en cours est recalculé, SwiftUI n'intervient pas), les notes s'écrivent sur disque un instant après la dernière modification, hors du fil principal, la barre de progression n'est rafraîchie que quand l'île est ouverte, et la fenêtre épouse la taille de l'île.

## Dépannage

<details>
<summary><b>Les notifications ne s'affichent pas alors que l'Accessibilité est activée</b></summary>

macOS associe l'autorisation à une version précise de l'app. Après une mise à jour, l'interrupteur peut rester allumé sans plus s'appliquer. Dans **Réglages Système → Confidentialité et sécurité → Accessibilité**, sélectionnez Islet, **supprimez-le avec −**, puis rajoutez-le avec +.
</details>

<details>
<summary><b>Je ne peux plus répondre à une notification</b></summary>

La réponse passe par le bouton « Répondre » de la bannière macOS, qui ne reste que quelques secondes à l'écran. Pour **Messages**, Islet sait répondre même après. Pour les autres apps, choisissez le style **Alertes** (bannière persistante) dans **Réglages Système → Notifications → [l'app]**.
</details>

<details>
<summary><b>Aucune notification n'arrive pendant un mode Concentration</b></summary>

Islet voit les mêmes bannières que vous : si un mode Concentration les masque, elles n'arrivent pas non plus dans l'île.
</details>

<details>
<summary><b>La pochette ou les commandes de lecture ne marchent pas</b></summary>

Vérifiez **Réglages Système → Confidentialité et sécurité → Automatisation → Islet** : Musique et Spotify doivent être cochés.
</details>

<details>
<summary><b>Mon Mac n'a pas d'encoche</b></summary>

Islet simule une encoche en haut de l'écran principal. Désactivable dans **Réglages → Général → Afficher sur les Mac sans encoche**.
</details>

## Limites connues

- **Lecture en cours** : seuls Musique et Spotify sont pris en charge. Depuis macOS 15.4, l'API qui expose le « Now Playing » global (navigateurs, etc.) est réservée à Apple.
- **Notifications** : seules celles arrivées pendant qu'Islet tourne sont visibles (pas d'historique antérieur).
- Le HUD de volume natif de macOS reste affiché en plus de celui d'Islet.
- Pas de contrôle de la luminosité (API privée, non retenue).

## Contribuer

Les contributions sont les bienvenues : lisez [CONTRIBUTING.md](CONTRIBUTING.md). Pour une faille de sécurité, suivez [SECURITY.md](SECURITY.md).

## Licence

[MIT](LICENSE) © 2026 Timothé Magnani. Inspiré par la Dynamic Island d'iOS, Alcove, NotchNook et DynamicLake. Projet indépendant, sans lien avec Apple.
