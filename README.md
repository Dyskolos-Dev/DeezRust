# DeezRust

Client Deezer de bureau, moderne, écrit entièrement en Rust (Windows d'abord).

> **Projet non officiel, sans lien avec Deezer.** DeezRust utilise l'API privée de l'app web avec
> votre propre compte. Cela va à l'encontre des conditions d'utilisation de Deezer : votre compte
> pourrait être suspendu, et l'application peut cesser de fonctionner à tout moment. Vous
> l'utilisez à vos risques.

## Fonctionnalités

- **Musique** : accueil, Flow et mixes, recherche, albums, artistes, playlists, podcasts, paroles
  synchronisées, coups de cœur et historique.
- **Son** : jusqu'au FLAC selon votre abonnement, enchaînement sans blanc, fondu enchaîné,
  égaliseur, normalisation du volume, choix de la sortie audio.
- **Hors connexion** : téléchargez des titres, des albums et des playlists. Les playlists
  téléchargées suivent leurs changements sur Deezer. Sans réseau, DeezRust s'ouvre directement sur
  vos téléchargements, puis se reconnecte tout seul.
- **Discord** : le titre en cours s'affiche sur votre profil (voir
  [la configuration](#discord)).
- **Windows** : touches multimédias, zone de notification, raccourcis globaux, mini-lecteur,
  notifications de changement de titre, lancement au démarrage.
- **Mises à jour** : vérifiées au démarrage puis toutes les 6 heures, installées quand vous
  quittez l'application. Tout se règle dans *Réglages › Mises à jour*.

L'interface existe en français et en anglais, en thème clair ou sombre.

## Installation

Depuis la page [Releases](https://github.com/Dyskolos-Dev/DeezRust/releases), prenez au choix :

- `DeezRust-Setup-<version>-x64.exe` : l'installateur. Il s'installe pour votre compte Windows
  seulement, sans droits d'administrateur ;
- `DeezRust-<version>-x64-portable.zip` : la version portable, à décompresser où vous voulez.

`SHA256SUMS` permet de vérifier les fichiers.

Au premier lancement, choisissez **Se connecter avec Deezer**, ou collez votre ARL (le cookie `arl`
de deezer.com). L'ARL donne accès à votre compte : ne le partagez avec personne. DeezRust
l'enregistre chiffré, lisible uniquement par votre compte Windows.

### Téléchargements

Les fichiers sont chiffrés et ne se lisent que dans DeezRust : il n'y a pas d'export. Le dossier, la
qualité, la taille maximale et l'usage des connexions limitées se choisissent dans les réglages.
Se déconnecter ne supprime pas les téléchargements ; *Réglages › Téléchargements* permet de les
effacer.

### Raccourcis globaux

À activer dans *Réglages › Système*. Ils fonctionnent depuis n'importe quelle application.

| Raccourci | Action |
|---|---|
| `Ctrl + Alt + Espace` | Lecture / pause |
| `Ctrl + Alt + →` / `←` | Titre suivant / précédent |
| `Ctrl + Alt + ↑` / `↓` | Volume plus / moins |

## Compiler

Il faut [Rust](https://rustup.rs) stable et, sous Windows, les outils de compilation C++ de Visual
Studio.

```sh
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

GitHub Actions compile alors l'application, crée l'installateur et publie la release. Un tag avec un
suffixe (`v0.2.0-beta.1`) donne une préversion, proposée seulement sur le canal Bêta. Les détails
sont dans [`packaging/README.md`](packaging/README.md).

## Architecture

| Crate | Rôle |
|---|---|
| `crates/core` (`dz-core`) | Modèle de données, réglages, chemins |
| `crates/deezer` (`dz-deezer`) | Client API Deezer (auth ARL, catalogue, bibliothèque, flux, paroles, déchiffrement) |
| `crates/player` (`dz-player`) | Moteur audio : décodage, sortie, file, gapless, crossfade, égaliseur, normalisation |
| `crates/offline` (`dz-offline`) | Téléchargements et bibliothèque hors ligne (cache chiffré) |
| `crates/desktop` (`dz-desktop`) | Discord RPC, contrôles média Windows, zone de notification, raccourcis globaux |
| `crates/updater` (`dz-updater`) | Mises à jour automatiques depuis les releases GitHub |
| `crates/app` (`deezrust`) | Application (UI iced) |

---

<p align="center">Made with ❤️ by <a href="https://dyskolos.fr">Dyskolos_</a></p>
