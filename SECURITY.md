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
et le contenu de `notes.json`. Un autre processus de la même session est
*partiellement* dans le périmètre (il peut envoyer des métadonnées et des
notifications hostiles, pas lire la mémoire d'Islet).

Hors périmètre : un attaquant qui possède déjà le compte utilisateur, une
compromission de GTK/GLib/gdk-pixbuf/Mesa, un compositeur malveillant.

## Garde-fous implémentés

| Sujet | Mesure |
|---|---|
| Code `unsafe` | `#![forbid(unsafe_code)]` + lint `unsafe_code = "forbid"` ; aucune dépendance directe n'impose de `unsafe` à ce code |
| Processus externes | uniquement `wpctl` et `pactl subscribe` (événements de volume), chemins absolus dans des répertoires système (`/usr/bin`, `/usr/local/bin`…, jamais `$PATH`), argv fixe, jamais de shell, délai max 2 s, sortie bornée |
| Réseau | uniquement HTTPS pour les pochettes ; pas de redirection suivie, délai global 8 s, 4 Mio max, hôtes locaux refusés ; après résolution DNS, toute adresse loopback / privée / lien local / CGNAT / réservée (IPv4, IPv6, IPv4-mappée, NAT64, 6to4) est écartée avant connexion (anti-SSRF et DNS-rebinding) |
| Image | signature PNG/JPEG vérifiée et dimensions ≤ 4096 px **avant** décodage |
| Fichiers de pochette | `file://` absolu, sans `..`, fichier régulier ≤ 4 Mio |
| Texte non fiable | caractères de contrôle/bidi supprimés, longueurs plafonnées, balisage retiré ou échappé (Pango) |
| Notifications | en mémoire seulement, 40 maximum, texte brut, canal borné et limiteur de débit (rafale de 20, 5/s ; le surplus est abandonné) |
| Notes | dossier 0700, fichier 0600, écriture atomique, fichier illisible déplacé en `.bak` (jamais écrasé), taille et nombre bornés, symlinks refusés |
| Autostart | `Exec=` échappé selon la spec Desktop Entry |
| Panics | `unwrap`/`expect`/`panic` interdits en code de production (lints clippy) |
| Chaîne d'approvisionnement | `Cargo.lock` versionné, `cargo audit` et `cargo deny` en CI, flags de features minimaux |

## Limites connues

- Le décodage final des images est fait par GdkTexture/gdk-pixbuf (code C). Le
  filtrage amont réduit la surface mais ne l'élimine pas.
- Si un proxy est configuré par l'environnement (`HTTPS_PROXY`…), la résolution
  et le filtrage d'adresses sont délégués au proxy.
- Un client D-Bus hostile peut envoyer des messages très gros (jusqu'à la limite
  du bus) : ils sont alloués avant d'être tronqués (pic mémoire transitoire).
- Le minuteur utilise l'horloge monotone : il ne compte pas le temps de veille.
- `pactl subscribe` n'est pas tué à la fermeture d'Islet ; il se termine à son
  prochain événement (SIGPIPE).
- Le serveur de notifications n'est actif que s'il obtient le nom D-Bus
  `org.freedesktop.Notifications` (jamais en volant celui d'un autre démon) ;
  tout client de la session peut alors lui écrire.
- Aucune télémétrie, aucun fichier écrit hors `notes.json` et le `.desktop` d'autostart.
