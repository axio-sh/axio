FROM rust:1.98.1-bookworm@sha256:93ce27a88655056a51dbdd8f5f2d7ddc071c7b0070fb288a37b5a285fc83971e AS base

FROM base AS axio
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
RUN cargo build --release --locked

FROM base
RUN apt-get update -qq && apt-get install -y --no-install-recommends \
    bubblewrap fd-find hyperfine python3 python3-pyte ripgrep time && rm -rf /var/lib/apt/lists/*
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
RUN set -eux; \
    fetch() { curl -fsSL --retry 3 "$1" -o /tmp/release; echo "$2  /tmp/release" | sha256sum -c -; }; \
    mkdir -p /opt/fx /opt/opencode /opt/codex /opt/node; \
    fetch https://github.com/vercel-labs/fx/releases/download/v0.0.20/fx-linux-aarch64.tar.gz \
      cbe0e41a57e031d841f333a83ca18acc3dd0a33943ecbe91a428420a6adb72c8; \
    tar -xzf /tmp/release -C /opt/fx; \
    fetch https://github.com/anomalyco/opencode/releases/download/v2.5.1/opencode-linux-arm64.tar.gz \
      6afc1b953127381518082622e338aec53d4f11f4840d99c3123e3b8845f23372; \
    tar -xzf /tmp/release -C /opt/opencode; \
    fetch https://github.com/openai/codex/releases/download/rust-v0.177.1/codex-package-aarch64-unknown-linux-musl.tar.gz \
      0524f51c4a8a70af7d34b233fe637fb766283b6aa9803f73d4d9bbf0d8cde305; \
    tar -xzf /tmp/release -C /opt/codex; \
    fetch https://nodejs.org/dist/v26.15.0/node-v26.15.0-linux-arm64.tar.xz \
      9e5b85bcf94d014fa1790a3215f9d72974ad5832fa9f9b9459fa01d415fd30af; \
    tar -xJf /tmp/release --strip-components=1 -C /opt/node; \
    rm /tmp/release
ENV PATH="/opt/node/bin:/usr/local/bin:/usr/bin:/bin"
COPY bench/harnesses/install/pi/package*.json /opt/pi/
RUN npm ci --prefix /opt/pi --omit=dev --no-audit --no-fund \
    && npm cache clean --force \
    && /usr/sbin/useradd --create-home benchmark
COPY --from=axio /src/target/release/axio /opt/axio/axio
USER benchmark
WORKDIR /tmp
