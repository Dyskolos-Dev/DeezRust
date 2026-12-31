# DeezRust

Client Deezer de bureau pour Windows et Linux, moderne, écrit entièrement en Rust.

> **Projet non officiel, sans lien avec Deezer.** DeezRust utilise l'API privée de l'app web avec
> votre propre compte. Cela va à l'encontre des conditions d'utilisation de Deezer : votre compte
> pourrait être suspendu, et l'application peut cesser de fonctionner à tout moment. Vous
> l'utilisez à vos risques.

## Fonctionnalités

- **Musique** : accueil, Flow et mixes, recherche, albums, artistes, playlists, podcasts, paroles
  synchronisées, coups de cœur et historique.
- **Son** : jusqu'au FLAC selon votre abonnement, enchaînement sans blanc, fondu enchaîné,
  égaliseur, normalisation du volume, choix de la sortie audio.
- **Reprise** : à l'ouverture, le dernier titre et sa file d'attente reviennent, en pause, là où
  vous les aviez laissés.
- **Hors connexion** : téléchargez des titres, des albums et des playlists. Les playlists
  téléchargées suivent leurs changements sur Deezer. Sans réseau, DeezRust s'ouvre directement sur
  vos téléchargements, puis se reconnecte tout seul.
- **Télécommande sur téléphone** : contrôlez DeezRust depuis le navigateur de votre téléphone, sans
  rien y installer (voir [la télécommande](#télécommande-sur-téléphone)). En **mode soirée**, vos
  invités scannent un QR code et ajoutent des titres à la file, sans pouvoir toucher au reste.
- **Discord** : le titre en cours s'affiche sur votre profil (voir
  [la configuration](#discord)).
- **Windows** : touches multimédias, zone de notification, raccourcis globaux, mini-lecteur,
  notifications de changement de titre, lancement au démarrage.
- **Linux** (X11 et Wayland) : contrôles du lecteur dans votre bureau (MPRIS) et touches
  multimédias, zone de notification quand le bureau en a une, mini-lecteur, notifications,
  lancement à l'ouverture de la session. Les raccourcis globaux n'existent que sous X11.
- **Mises à jour** : vérifiées au démarrage puis toutes les 6 heures. Sous Windows et avec
  l'AppImage, elles s'installent quand vous quittez l'application ; avec le `.deb` ou le `.tar.gz`,
  DeezRust vous prévient et ouvre la page de téléchargement. Tout se règle dans
  *Réglages › Mises à jour*.

L'interface existe en français et en anglais, en thème clair ou sombre.

## Installation

Tout est sur la page [Releases](https://github.com/Dyskolos-Dev/DeezRust/releases).
`SHA256SUMS` permet de vérifier les fichiers.

### Windows

Au choix :

- `DeezRust-Setup-<version>-x64.exe` : l'installateur. Il s'installe pour votre compte Windows
  seulement, sans droits d'administrateur ;
- `DeezRust-<version>-x64-portable.zip` : la version portable, à décompresser où vous voulez.

### Linux

Pour un PC 64 bits (x86_64) avec une distribution de 2022 ou plus récente (glibc 2.35 : Ubuntu
22.04, Debian 12, Fedora 36…). Au choix :

| Fichier | Pour qui | Mises à jour |
|---|---|---|
| `DeezRust-<version>-x86_64.AppImage` | Toutes les distributions, sans rien installer | Automatiques |
| `deezrust_<version>_amd64.deb` | Ubuntu, Debian, Linux Mint et leurs dérivées | Annoncées, à installer vous-même |
| `DeezRust-<version>-linux-x86_64.tar.gz` | Ceux qui préfèrent tout placer à la main | Annoncées, à installer vous-même |

**AppImage** : rangez le fichier dans un dossier à vous, rendez-le exécutable (clic droit ›
Propriétés, ou la commande ci-dessous), puis ouvrez-le.

```sh
chmod +x DeezRust-*-x86_64.AppImage
./DeezRust-*-x86_64.AppImage
```

- FUSE 2 n'est pas nécessaire. Si votre système ne peut pas monter l'image, ajoutez
  `--appimage-extract-and-run` juste après le nom du fichier.
- Une mise à jour remplace le fichier sans changer son nom : vous pouvez l'appeler
  `DeezRust.AppImage`. Il doit rester dans un dossier où vous pouvez écrire ; sinon, DeezRust
  annonce seulement les nouvelles versions.

**.deb** : ouvrez-le avec votre logithèque, ou :

```sh
sudo apt install ./deezrust_*_amd64.deb
```

**tar.gz** : lancez `bin/deezrust` depuis le dossier décompressé, ou copiez `bin` et `share` dans
`~/.local` pour avoir DeezRust dans le menu des applications.

La fenêtre **Se connecter avec Deezer** utilise WebKitGTK 4.1. Le `.deb` l'installe avec lui ;
ailleurs, prenez-le dans votre distribution (`libwebkit2gtk-4.1-0` sous Debian et Ubuntu,
`webkit2gtk4.1` sous Fedora, `webkit2gtk-4.1` sous Arch). Sans lui, tout le reste marche : collez
votre ARL.

### Premier lancement

Choisissez **Se connecter avec Deezer**, ou collez votre ARL (le cookie `arl` de deezer.com). L'ARL
donne accès à votre compte : ne le partagez avec personne.

- **Sous Windows**, DeezRust l'enregistre chiffré, lisible uniquement par votre compte Windows.
- **Sous Linux**, il est chiffré avec une clé gardée dans votre trousseau (GNOME, KWallet, ou tout
  autre qui offre le « Secret Service »). La clé des téléchargements est protégée de la même façon.
  Sans trousseau, ces fichiers ne sont pas chiffrés : seul votre compte peut les ouvrir, et ils
  rejoignent le trousseau dès qu'il y en a un.

### Téléchargements

Les fichiers sont chiffrés et ne se lisent que dans DeezRust : il n'y a pas d'export. Le dossier, la
qualité, la taille maximale et l'usage des connexions limitées se choisissent dans les réglages.
Se déconnecter ne supprime pas les téléchargements ; *Réglages › Téléchargements* permet de les
effacer.

### Télécommande sur téléphone

Cliquez sur le téléphone en haut de la fenêtre, activez la télécommande, puis scannez le QR code avec
l'appareil photo du téléphone. Lecture, volume, file d'attente, recherche et bibliothèque se
contrôlent alors depuis son navigateur. *Réglages › Téléphone* liste les téléphones associés et permet
de les retirer.

Dans *File d'attente*, tirez une ligne par sa poignée ≡ pour la déplacer, ou vers la gauche pour la
retirer. Le bouton ⋯ permet de la lire ensuite ou en dernier, de la monter ou de la descendre ;
ailleurs, il ajoute un titre, un album ou une playlist à la file.

**Mode soirée** : depuis la même fenêtre, ou depuis votre téléphone associé, lancez une soirée et
montrez son QR code à vos invités. Chacun donne un prénom, cherche des titres et les ajoute après
celui qui passe, à tour de rôle, avec cinq titres en attente au plus. Ils voient la suite de la file,
peuvent reprendre leurs propres titres, et rien d'autre. Vous voyez qui a ajouté quoi sur votre
téléphone, et vous pouvez renvoyer quelqu'un. Terminer la soirée, ou fermer DeezRust, coupe l'accès
de tout le monde ; la suivante aura un autre code.

- Le téléphone et l'ordinateur doivent être sur le même réseau, par exemple le Wi-Fi de la maison.
- Un téléphone reste associé quand DeezRust ou l'ordinateur redémarre, et après une mise à jour.
  Si la box donne une autre adresse à l'ordinateur, la plupart des téléphones le retrouvent par son
  nom ; sinon, scannez le nouveau code.
- **iPhone** : ajoutez la télécommande à l'écran d'accueil (Partager › *Sur l'écran d'accueil*), puis
  ouvrez l'icône dans les dix minutes. Sans icône, l'iPhone oublie la télécommande après une semaine
  sans visite. Si l'icône affiche un numéro, rouvrez la télécommande dans le navigateur, et acceptez-le.
- **Pare-feu Windows** : la première fois, Windows demande s'il faut autoriser DeezRust sur le réseau.
  Acceptez pour les réseaux privés. En cas de refus, cochez DeezRust dans *Sécurité Windows ›
  Pare-feu et protection réseau › Autoriser une application via le pare-feu*. Le Wi-Fi de chez vous doit être un
  « Réseau privé » dans *Paramètres › Réseau et Internet › Wi-Fi › Propriétés*.
- **Pare-feu Linux** : s'il y en a un, ouvrez le port 47800 (TCP), avec `sudo ufw allow 47800/tcp`
  ou `sudo firewall-cmd --permanent --add-port=47800/tcp && sudo firewall-cmd --reload`.
  Pour que les téléphones retrouvent l'ordinateur par son nom, ouvrez aussi le port 5353 (UDP).
- Désactivée au départ, la télécommande n'ouvre alors aucun port. Ne l'activez pas sur un Wi-Fi
  public : la connexion entre le téléphone et l'ordinateur n'est pas chiffrée.

### Raccourcis globaux

À activer dans *Réglages › Système*. Ils fonctionnent depuis n'importe quelle application (sous
Linux, avec X11 seulement : Wayland réserve le clavier à la fenêtre active).

| Raccourci | Action |
|---|---|
| `Ctrl + Alt + Espace` | Lecture / pause |
| `Ctrl + Alt + →` / `←` | Titre suivant / précédent |
| `Ctrl + Alt + ↑` / `↓` | Volume plus / moins |

## Compiler

Il faut [Rust](https://rustup.rs) stable et :

- sous Windows, les outils de compilation C++ de Visual Studio ;
- sous Linux, un compilateur C et les bibliothèques de développement d'ALSA. La fenêtre de
  connexion, un programme à part, demande aussi GTK 3 et WebKitGTK 4.1. Sous Debian et Ubuntu :

  ```sh
  sudo apt install build-essential pkg-config libasound2-dev libdbus-1-dev \
    libgtk-3-dev libwebkit2gtk-4.1-dev
  ```

```sh
cargo build -p dz-login --release   # Linux seulement : la fenêtre de connexion
cargo run -p deezrust --release
```

| Option | Effet |
|---|---|
| `--mock` | Données fictives, sans compte ni réseau, pour travailler sur l'interface |
| `--minimized` | Démarre en arrière-plan |

Les vérifications à passer avant de proposer un changement :

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### Discord

DeezRust utilise sa propre application Discord (`DISCORD_APP_ID` dans
`crates/desktop/src/discord.rs`) : rien à configurer, il suffit que Discord soit ouvert. Tout se
règle dans *Réglages › Discord* (activer, afficher en pause, pochette, bouton « Écouter sur Deezer »).

Pour utiliser une autre application, créez-la sur <https://discord.com/developers/applications>
(son nom est celui que Discord affiche après « Écoute »), mettez son **Application ID** dans
`DISCORD_APP_ID`, puis recompilez.

### Publier une version

1. Changez `version` sous `[workspace.package]` dans `Cargo.toml`, et fusionnez sur `main`.
2. Poussez le tag qui correspond exactement à cette version :

   ```sh
   git tag v0.2.0 && git push origin v0.2.0
   ```

GitHub Actions compile alors l'application pour Windows et Linux, crée l'installateur et les paquets,
et publie la release une fois que tout est prêt. Un tag avec un
suffixe (`v0.2.0-beta.1`) donne une préversion, proposée seulement sur le canal Bêta. Les détails
sont dans [`packaging/README.md`](packaging/README.md).

## Architecture

| Crate | Rôle |
|---|---|
| `crates/core` (`dz-core`) | Modèle de données, réglages, chemins |
| `crates/deezer` (`dz-deezer`) | Client API Deezer (auth ARL, catalogue, bibliothèque, flux, paroles, déchiffrement) |
| `crates/player` (`dz-player`) | Moteur audio : décodage, sortie, file, gapless, crossfade, égaliseur, normalisation |
| `crates/offline` (`dz-offline`) | Téléchargements et bibliothèque hors ligne (cache chiffré) |
| `crates/desktop` (`dz-desktop`) | Discord RPC, contrôles média, zone de notification, raccourcis globaux |
| `crates/updater` (`dz-updater`) | Mises à jour automatiques depuis les releases GitHub |
| `crates/remote` (`dz-remote`) | Télécommande sur téléphone : serveur local et application web |
| `crates/login` (`deezrust-login`) | Fenêtre de connexion sous Linux (WebKitGTK) |
| `crates/app` (`deezrust`) | Application (UI iced) |

---

<p align="center">Made with ❤️ by <a href="https://dyskolos.fr">Dyskolos_</a></p>
