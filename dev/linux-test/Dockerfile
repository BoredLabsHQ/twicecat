# Ubuntu 26.04, as the Linux jobs of CI, with what the workspace needs to build
# and what its Linux tests need to run: PipeWire, WirePlumber and an X server.
# For testing only: the packages are built in dev/ubuntu-24.04, for its older
# glibc. scripts/linux-container.sh builds and runs it.
FROM ubuntu:26.04
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential ca-certificates clang-22 curl git jq lld lld-22 pkg-config python3 rsync unzip \
    libxkbcommon-dev libwayland-dev libx11-dev libdbus-1-dev libssl-dev libglib2.0-dev \
    libasound2-dev libpipewire-0.3-dev libudev-dev \
    dbus fonts-dejavu-core libx11-xcb1 libxkbcommon-x11-0 mesa-vulkan-drivers pipewire pipewire-bin wireplumber xvfb \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup PATH=/opt/cargo/bin:$PATH CC=clang-22 CXX=clang++-22
RUN curl -fsSL --proto '=https' --tlsv1.2 https://sh.rustup.rs \
    | CARGO_HOME=/opt/cargo sh -s -- -y --profile minimal --component rustfmt,clippy --default-toolchain 1.97.1 --no-modify-path \
    && chmod -R a+rwX /opt/rustup
COPY --chmod=755 desktop-session.sh /usr/local/bin/desktop-session
# The volumes take their owner from these directories.
RUN mkdir -p /work /home/dev && chown 1000:1000 /work /home/dev
ENV HOME=/home/dev CARGO_HOME=/home/dev/cargo CARGO_TARGET_DIR=/home/dev/target
USER 1000:1000
WORKDIR /work
