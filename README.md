# DeezRust

Client Deezer de bureau, moderne, écrit entièrement en Rust (Windows d'abord).

> Projet non officiel, sans lien avec Deezer. Il utilise l'API privée de l'app web avec le compte
> de l'utilisateur ; cela va à l'encontre des CGU de Deezer et peut cesser de fonctionner à tout moment.

## Architecture

| Crate | Rôle |
|---|---|
| `crates/core` (`dz-core`) | Modèle de données, réglages, chemins |
| `crates/deezer` (`dz-deezer`) | Client API Deezer (auth ARL, catalogue, bibliothèque, flux, paroles, déchiffrement) |
| `crates/player` (`dz-player`) | Moteur audio : décodage, sortie, file, gapless, crossfade, égaliseur, normalisation |
| `crates/offline` (`dz-offline`) | Téléchargements et bibliothèque hors-ligne (cache chiffré) |
| `crates/desktop` (`dz-desktop`) | Discord RPC, contrôles média Windows, barre des tâches, raccourcis globaux |
| `crates/updater` (`dz-updater`) | Mises à jour automatiques depuis les releases GitHub |
| `crates/app` (`deezrust`) | Application (UI iced) |

## Build

```sh
cargo run -p deezrust --release
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```
