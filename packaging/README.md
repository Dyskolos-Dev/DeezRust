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

## Linux packages

`linux/build.sh [folder]` builds the app, its login helper, and three packages for x86_64:

| File | Content |
|---|---|
| `DeezRust-<version>-x86_64.AppImage` | Both programs; the static runtime needs no FUSE 2 |
| `deezrust_<version>_amd64.deb` | The same in `/usr`; WebKitGTK 4.1 is only recommended |
| `DeezRust-<version>-linux-x86_64.tar.gz` | The same, as a `bin` + `share` prefix |

- `deezrust` and `deezrust-login` must stay side by side. Only the second is linked to WebKitGTK,
  which is never bundled: the AppImage uses the system's, and without it the app asks for an ARL.
- They are built on Ubuntu 22.04 (`linux/Dockerfile`), so they need glibc 2.35 or newer. CI and the
  release workflow use that same image.
- The only tool downloaded is the AppImage runtime, pinned by its SHA-256 in `build.sh`.
- `dz-updater` replaces a running AppImage with the asset named `DeezRust-*-x86_64.AppImage`,
  checked against `SHA256SUMS`. The other two, and an AppImage in a folder it cannot write to, only
  announce the new version. A release without any file for Linux is not offered there.

From Windows (Git Bash) or any system with Docker, on a copy of the working tree:

```sh
packaging/linux/dev.sh packaging/linux/build.sh /target/dist   # prints the container's name
docker cp <container>:/target/dist .
packaging/linux/dev.sh --clean                                 # when you are done
```

To try an update out, build with `DEEZRUST_UPDATE_API=http://127.0.0.1:<port>`: that build asks this
address instead of `https://api.github.com`. It is fixed when compiling, and never set for a release.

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

`.github/workflows/release.yml` then builds for Windows and Linux in separate jobs. Once both have
succeeded, a last one makes `SHA256SUMS` and publishes the release with it,
`DeezRust-Setup-<version>-x64.exe`, `DeezRust-<version>-x64-portable.zip` and the Linux packages.
Versions already installed look for these names: do not change them.
The workflow refuses a tag that differs from the Cargo version: the app compares its own
`CARGO_PKG_VERSION` with the release tag, so a mismatch would offer the same update forever.
