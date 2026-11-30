FROM docker.io/library/rust:1-bookworm

RUN rustup component add rustfmt clippy \
 && apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      build-essential \
      pkg-config \
      libasound2-dev \
      libx11-dev \
      libxi-dev \
      libxcursor-dev \
      libxrandr-dev \
      libxkbcommon-dev \
      libwayland-dev \
      libgl1-mesa-dev \
      libegl1-mesa-dev \
 && rm -rf /var/lib/apt/lists/*

WORKDIR /work
