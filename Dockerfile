# syntax=docker/dockerfile:1

# ---------------------------------------------------------------------------
# Stage 1: build the daemon
# ---------------------------------------------------------------------------
FROM rust:1.85-bookworm AS builder

WORKDIR /build

# Copy only what is needed for a cached dependency build.
COPY Cargo.toml ./
COPY src ./src

RUN cargo build --release --bin win-agent-sandbox

# ---------------------------------------------------------------------------
# Stage 2: minimal runtime image
# ---------------------------------------------------------------------------
FROM debian:bookworm-slim AS runtime

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        wine64 \
        xvfb \
        openbox \
        winetricks \
        x11-utils \
        libgl1 \
        libegl1 \
        libgtk-3-0 \
        fonts-liberation \
        fonts-dejavu-core \
        cabextract \
        curl \
        ca-certificates \
    && rm -rf /var/lib/apt/lists/*

# Unprivileged runtime user. Wine and Xvfb do not need root.
RUN useradd --create-home --shell /usr/sbin/nologin winagent

COPY --from=builder /build/target/release/win-agent-sandbox /usr/local/bin/win-agent-sandbox
COPY configs/openbox/rc.xml /etc/openbox/rc.xml
COPY scripts/entrypoint.sh /usr/local/bin/entrypoint.sh
COPY scripts/build-wine-base.sh /usr/local/bin/build-wine-base.sh

RUN chmod +x /usr/local/bin/entrypoint.sh /usr/local/bin/build-wine-base.sh \
    && mkdir -p /opt/wine-base /var/lib/win-agent-sandbox \
    && chown -R winagent:winagent /var/lib/win-agent-sandbox

USER winagent
ENV WIN_AGENT_WINE_BASE=/opt/wine-base \
    WIN_AGENT_SESSION_ROOT=/var/lib/win-agent-sandbox/sessions \
    WIN_AGENT_STDIO=true \
    WIN_AGENT_LOG_LEVEL=info \
    WINEPREFIX=/opt/wine-base \
    WINEDEBUG=-all

VOLUME ["/workspace"]
WORKDIR /workspace

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
CMD ["--stdio"]
