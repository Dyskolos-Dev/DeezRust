#!/usr/bin/env bash
# Runs a command on Linux, in Docker, on a copy of this working tree (uncommitted changes included):
#   packaging/linux/dev.sh cargo test -p dz-desktop
# Each working tree has a container and a build folder of its own; the crates are shared.
#   packaging/linux/dev.sh --clean     removes both when you are done.
# Files made in the container stay there: `docker cp <container>:/path .` brings them back.
set -euo pipefail
export MSYS_NO_PATHCONV=1
root=$(git rev-parse --show-toplevel)
cd "$root"
name="dzlinux-$(basename "$root" | tr -c 'A-Za-z0-9\n' '-' | cut -c1-24)-$(printf %s "$root" | cksum | cut -d' ' -f1)"
# Another Dockerfile, another image.
image=deezrust-linux:$(tr -d '\r' < packaging/linux/Dockerfile | cksum | cut -d' ' -f1)
if [ "${1:-}" = --clean ]; then
  docker rm -f "$name" >/dev/null 2>&1 || true
  docker volume rm "$name" >/dev/null 2>&1 || true
  exit
fi
docker image inspect $image >/dev/null 2>&1 || docker build -t $image - < packaging/linux/Dockerfile
running=$(docker inspect -f '{{.State.Running}} {{.Config.Image}}' "$name" 2>/dev/null || true)
if [ "$running" != "true $image" ]; then
  docker rm -f "$name" >/dev/null 2>&1 || true
  docker run -d --init --name "$name" -e CARGO_BUILD_JOBS="${JOBS:-8}" -e XDG_RUNTIME_DIR=/tmp \
    -v dz-cargo:/root/.cargo/registry -v "$name":/target $image sleep infinity >/dev/null
fi
docker exec "$name" sh -c 'find /src -mindepth 1 -delete'
git ls-files -z -co --exclude-standard | while IFS= read -r -d '' f; do [ -e "$f" ] && printf '%s\0' "$f"; done \
  | tar -c --null -T - | docker exec -i "$name" tar -x -C /src
echo "[$name]" >&2
exec docker exec "$name" "$@"
