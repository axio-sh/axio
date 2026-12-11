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
# BuildKit sets TARGETARCH: arm64 for the OrbStack runs, amd64 on GitHub's
# hosted runners. Each archive is pinned by its release hash.
ARG TARGETARCH
RUN set -eux; \
    fetch() { curl -fsSL --retry 3 "$1" -o /tmp/release; echo "$2  /tmp/release" | sha256sum -c -; }; \
    case "$TARGETARCH" in \
      arm64) fx=fx-linux-aarch64.tar.gz; fx_sum=cbe0e41a57e031d841f333a83ca18acc3dd0a33943ecbe91a428420a6adb72c8; \
             oc=opencode-linux-arm64.tar.gz; oc_sum=6afc1b953127381518082622e338aec53d4f11f4840d99c3123e3b8845f23372; \
             cx=codex-package-aarch64-unknown-linux-musl.tar.gz; cx_sum=0524f51c4a8a70af7d34b233fe637fb766283b6aa9803f73d4d9bbf0d8cde305; \
             nd=node-v26.15.0-linux-arm64.tar.xz; nd_sum=9e5b85bcf94d014fa1790a3215f9d72974ad5832fa9f9b9459fa01d415fd30af ;; \
      amd64) fx=fx-linux-x86_64.tar.gz; fx_sum=20bd61ac3d0558344d540f114d05088fc9f9f4cfeacfed394e785c9ac5af684a; \
             oc=opencode-linux-x64.tar.gz; oc_sum=44fb9fb3de611c98ea42a1f5b5fc016952044f69afafd392b86f867b64291def; \
             cx=codex-package-x86_64-unknown-linux-musl.tar.gz; cx_sum=adddda54e486a41e38b700771d4bb0da1a1d51cc77a2b57dbd0ebfb08f06abf3; \
             nd=node-v26.15.0-linux-x64.tar.xz; nd_sum=8cca2e7a67e8e7d21ba7929638b18c5ad1c77a3229c1105b687dd1522b7c3fc6 ;; \
      *) echo "unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    mkdir -p /opt/fx /opt/opencode /opt/codex /opt/node; \
    fetch "https://github.com/vercel-labs/fx/releases/download/v0.0.20/$fx" "$fx_sum"; \
    tar -xzf /tmp/release -C /opt/fx; \
    fetch "https://github.com/anomalyco/opencode/releases/download/v2.5.1/$oc" "$oc_sum"; \
    tar -xzf /tmp/release -C /opt/opencode; \
    fetch "https://github.com/openai/codex/releases/download/rust-v0.177.1/$cx" "$cx_sum"; \
    tar -xzf /tmp/release -C /opt/codex; \
    fetch "https://nodejs.org/dist/v26.15.0/$nd" "$nd_sum"; \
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
