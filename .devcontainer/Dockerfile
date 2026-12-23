FROM rust:1.100.1-trixie

ARG RUST_TOOLCHAIN=1.100.1

# mingw-w64: linker and import libraries for the x86_64-pc-windows-gnu target.
# fontconfig/xkbcommon/wayland/x11: native Linux build of the GUI.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        gcc-mingw-w64-x86-64 \
        pkg-config \
        libfontconfig1-dev \
        libxkbcommon-dev \
        libwayland-dev \
        libx11-dev \
        libxcursor-dev \
        libxrandr-dev \
        libxi-dev \
        libgl-dev \
        binutils \
    && rm -rf /var/lib/apt/lists/*

RUN rustup toolchain install "$RUST_TOOLCHAIN" --profile minimal \
        --component rustfmt --component clippy \
        --target x86_64-pc-windows-gnu \
        --target wasm32-unknown-unknown \
    && rustup default "$RUST_TOOLCHAIN"

ENV CARGO_TARGET_DIR=/cargo-target
