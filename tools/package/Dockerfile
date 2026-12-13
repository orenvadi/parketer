# Build environment for the Linux release: Ubuntu 22.04, so that the binary
# needs at most glibc 2.35 and runs on Ubuntu 22.04 and anything newer.
#
#   docker build -t parketer-build tools/package
#   (used by tools/package/appimage.sh)
FROM ubuntu:22.04

ARG RUST_VERSION=1.100.1
ENV DEBIAN_FRONTEND=noninteractive

# Headers of the system libraries GPUI links against or loads at run time.
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates curl build-essential pkg-config cmake clang \
        libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev \
        libwayland-dev libfontconfig-dev libfreetype-dev libvulkan-dev \
        libssl-dev libzstd-dev file \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal \
        --default-toolchain ${RUST_VERSION} \
    && chmod -R a+rwX /opt/cargo /opt/rustup

WORKDIR /src
