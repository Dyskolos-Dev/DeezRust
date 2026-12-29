#!/usr/bin/env bash
# Builds DeezRust and its three Linux packages (x86_64) into <folder> (default: dist):
#   DeezRust-<version>-x86_64.AppImage, deezrust_<version>_amd64.deb and
#   DeezRust-<version>-linux-x86_64.tar.gz, the names that dz-updater looks for.
# Runs in the environment of the Dockerfile beside it: CI does, and here
#   packaging/linux/dev.sh packaging/linux/build.sh /target/dist
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
mkdir -p "${1:-dist}"
out=$(cd "${1:-dist}" && pwd)
cd "$root"

# The AppImage's first bytes, which mount the rest. Static: FUSE 2 is not needed.
runtime_url=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

id=$(cargo pkgid -p deezrust)
version=${id##*[@#]}
target=${CARGO_TARGET_DIR:-target}
cargo build --release --locked -p deezrust -p dz-login
# After it: some crates are built again when this changes.
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(date +%s)}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rm -f "$out/DeezRust-$version-x86_64.AppImage" "$out/deezrust_${version}_amd64.deb" \
  "$out/DeezRust-$version-linux-x86_64.tar.gz"

# ---- What the three have in common: a prefix ----
tree=$work/tree
install -Dm755 -t "$tree/bin" "$target/release/deezrust" "$target/release/deezrust-login"
install -Dm644 -t "$tree/share/applications" "$here/deezrust.desktop"
for size in 16 24 32 48 64 128 256 512; do
  install -Dm644 "assets/brand/generated/icon-$size.png" \
    "$tree/share/icons/hicolor/${size}x$size/apps/deezrust.png"
done
metainfo=$tree/share/metainfo/fr.dyskolos.DeezRust.metainfo.xml
install -Dm644 "$here/fr.dyskolos.DeezRust.metainfo.xml" "$metainfo"
sed -i "/build.sh fills in/d; s/@VERSION@/$version/g; s/@DATE@/$(date -u -d "@$SOURCE_DATE_EPOCH" +%F)/g" \
  "$metainfo"
install -Dm644 -t "$tree/share/doc/deezrust" "$here/copyright" crates/app/assets/fonts/Inter-LICENSE.txt
desktop-file-validate "$tree/share/applications/deezrust.desktop"
appstreamcli validate --no-net "$metainfo"

# ---- tar.gz ----
name=DeezRust-$version-linux-x86_64
mkdir "$work/archive"
cp -a "$tree" "$work/archive/$name"
tar -C "$work/archive" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$SOURCE_DATE_EPOCH" \
  -c "$name" | gzip -9n > "$out/$name.tar.gz"

# ---- .deb ----
deb=$work/deb
mkdir -p "$deb/DEBIAN"
cp -a "$tree" "$deb/usr"
# A pre-release comes before its release: 1.2.0~beta.1 < 1.2.0.
deb_version=${version/-/\~}
printf 'deezrust (%s) stable; urgency=medium\n\n  * %s\n\n -- %s  %s\n' "$deb_version" \
  "https://github.com/Dyskolos-Dev/DeezRust/releases/tag/v$version" \
  "Dyskolos_ <Dyskolos-Dev@users.noreply.github.com>" \
  "$(date -u -R -d "@$SOURCE_DATE_EPOCH")" | gzip -9n > "$deb/usr/share/doc/deezrust/changelog.gz"
# The libraries each program is linked to, with the versions they need. Only the login window needs
# the helper's (WebKitGTK).
mkdir -p "$work/shlibs/debian"
printf 'Source: deezrust\n\nPackage: deezrust\nArchitecture: amd64\n' > "$work/shlibs/debian/control"
linked=$(cd "$work/shlibs" && dpkg-shlibdeps -O -dDepends -e"$deb/usr/bin/deezrust" \
  -dRecommends -e"$deb/usr/bin/deezrust-login")
depends=$(sed -n 's/^shlibs:Depends=//p' <<< "$linked")
recommends=$(sed -n 's/^shlibs:Recommends=//p' <<< "$linked")
# Those it opens by itself: the window on X11 and Wayland.
opened="libwayland-client0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0"
# Drawing with the graphics card (otherwise it draws without), opening links, choosing a folder,
# and keeping the session in a keyring.
better="libegl1, libwayland-egl1, libvulkan1, mesa-vulkan-drivers, xdg-utils, xdg-desktop-portal, gnome-keyring | kwalletmanager"
cat > "$deb/DEBIAN/control" <<CONTROL
Package: deezrust
Version: $deb_version
Architecture: amd64
Maintainer: Dyskolos_ <Dyskolos-Dev@users.noreply.github.com>
Installed-Size: $(du -k -s --apparent-size "$deb/usr" | cut -f1)
Depends: $depends, $opened
Recommends: $recommends, $better
Section: sound
Priority: optional
Homepage: https://github.com/Dyskolos-Dev/DeezRust
Description: desktop client for Deezer
 A modern desktop client for Deezer: Flow and mixes, search, library, podcasts,
 synced lyrics, gapless playback, equalizer and offline listening.
 .
 This is an unofficial project, not affiliated with Deezer. It needs a Deezer
 account.
CONTROL
(cd "$deb" && find usr -type f -print0 | sort -z | xargs -0 md5sum) > "$deb/DEBIAN/md5sums"
chmod 644 "$deb/DEBIAN/md5sums"
# xz: Debian 11 cannot read Ubuntu's default (zstd).
dpkg-deb --root-owner-group -Zxz --build "$deb" "$out/deezrust_${version}_amd64.deb"

# ---- AppImage ----
# Nothing is bundled: the few libraries DeezRust is linked to are on every desktop, and WebKitGTK
# only works where it was installed.
app=$work/AppDir
mkdir "$app"
cp -a "$tree" "$app/usr"
ln -s usr/bin/deezrust "$app/AppRun"
ln -s usr/share/applications/deezrust.desktop "$app/deezrust.desktop"
cp "$tree/share/icons/hicolor/256x256/apps/deezrust.png" "$app/deezrust.png"
ln -s deezrust.png "$app/.DirIcon"
runtime=$target/appimage-runtime-$runtime_sha256
if [ ! -e "$runtime" ]; then
  curl -fsSL --retry 5 --retry-all-errors -o "$runtime.part" "$runtime_url"
  mv "$runtime.part" "$runtime"
fi
echo "$runtime_sha256  $runtime" | sha256sum -c --quiet || { rm -f "$runtime"; exit 1; }
mksquashfs "$app" "$work/image" -root-owned -noappend -no-progress -quiet -comp zstd -Xcompression-level 22
cat "$runtime" "$work/image" > "$out/DeezRust-$version-x86_64.AppImage"
chmod 755 "$out/DeezRust-$version-x86_64.AppImage"

ls -l "$out"
