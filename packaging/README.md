# Packaging

## Windows installer

`windows/deezrust.iss` is an [Inno Setup 6](https://jrsoftware.org/isinfo.php) script:

- per-user install in `%LOCALAPPDATA%\Programs\DeezRust`, no admin rights;
- Start-menu shortcut, optional desktop shortcut, uninstaller;
- silent upgrade with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS`, which is how
  `dz-updater` runs it; the app is started again afterwards. `/NORELAUNCH=1` skips that (used for
  installs scheduled for when the user quits the app);
- the version comes from the command line, never from the script.

Build it locally (after `cargo build -p deezrust --release`):

```powershell
iscc /DAppVersion=0.1.0 packaging\windows\deezrust.iss   # -> dist\DeezRust-Setup-0.1.0-x64.exe
```

`dz-updater` looks for a release asset named `DeezRust-Setup-*.exe` and checks it against the
`SHA256SUMS` asset, so keep that naming.

## Icon

The logo is `assets/brand/` (SVG, see its README). `assets/brand/generated/` holds what is made
from it and is **committed**, so CI and the installer need nothing extra:

- `icon-<size>.png` (Signature) and `icon-{dark,light,tinted}-<size>.png`, 16 to 512 px;
- `deezrust.ico` (16, 20, 24, 32, 40, 48, 64, 256 px).

`deezrust.ico` is the installer's `SetupIconFile`, and `crates/app/build.rs` embeds it in
`deezrust.exe` (Explorer, taskbar, Alt-Tab, Start menu and desktop shortcuts, uninstaller entry).
After changing an SVG, regenerate with `cargo run -p deezrust --example gen_brand` (resvg, no
external program) and commit the result. If the generated files are ever missing, create empty
placeholders with the same names first: the crates embed them, so they must exist to compile.

## Releasing

1. Set `version` under `[workspace.package]` in `Cargo.toml` and merge it.
2. Push the matching tag: `git tag v0.2.0 && git push origin v0.2.0`.
   Tags with a suffix (`v0.2.0-beta.1`, `v0.2.0-rc.1`) become GitHub pre-releases, which only the
   Beta update channel sees.

`.github/workflows/release.yml` then builds the app and installer and publishes the release with
`DeezRust-Setup-<version>-x64.exe`, `DeezRust-<version>-x64-portable.zip` and `SHA256SUMS`.
The workflow refuses a tag that differs from the Cargo version: the app compares its own
`CARGO_PKG_VERSION` with the release tag, so a mismatch would offer the same update forever.
