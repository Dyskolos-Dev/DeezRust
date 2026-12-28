# The Linux build and test environment (glibc 2.35: what it builds also runs on newer distributions).
# Used through packaging/linux/dev.sh.
FROM ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
  build-essential pkg-config curl ca-certificates git file cmake clang \
  libasound2-dev libdbus-1-dev libgtk-3-dev libwebkit2gtk-4.1-dev libxdo-dev \
  libayatana-appindicator3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libx11-dev libxcb1-dev libxi-dev libxrandr-dev libxcursor-dev libssl-dev \
  xvfb xauth x11-utils imagemagick dbus dbus-x11 mesa-vulkan-drivers libgl1-mesa-dri libegl1 \
  fonts-inter fonts-dejavu-core desktop-file-utils squashfs-tools playerctl \
  && rm -rf /var/lib/apt/lists/*
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal -c rustfmt -c clippy
ENV PATH=/root/.cargo/bin:$PATH CARGO_TARGET_DIR=/target
WORKDIR /src
