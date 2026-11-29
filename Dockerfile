# Where the server binary comes from.
#
#   source    (default) compile it here, in the stages below. `docker build .`
#             from a checkout needs nothing else.
#   prebuilt  copy a static musl binary from the build context instead, at
#             docker-bin/vuio-<arch> (vuio-amd64, vuio-arm64). This is what the
#             release workflow does with the binaries it has already built and
#             published, so the image takes seconds and nothing is compiled
#             twice. BuildKit skips the compile stages entirely in this mode.
ARG VUIO_BINARY=source

# ---- Chef Stage ----
FROM rust:1-alpine AS chef
RUN apk add --no-cache musl-dev perl build-base cmake
RUN cargo install cargo-chef
WORKDIR /app

# ---- Planner Stage ----
FROM chef AS planner
# cargo-chef needs every manifest in the workspace to build a recipe, so the
# whole crates tree is copied here. The sources are discarded with this stage.
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo chef prepare --recipe-path recipe.json

# ---- Builder Stage ----
FROM chef AS builder

# Declare TARGETARCH for this stage
ARG TARGETARCH

# Set up target architecture and install target
RUN if [ "$TARGETARCH" = "amd64" ]; then \
        export RUST_TARGET="x86_64-unknown-linux-musl"; \
    elif [ "$TARGETARCH" = "arm64" ]; then \
        export RUST_TARGET="aarch64-unknown-linux-musl"; \
    else \
        echo "Unsupported architecture: $TARGETARCH" && exit 1; \
    fi && \
    rustup target add $RUST_TARGET && \
    echo $RUST_TARGET > /tmp/rust_target

# Build dependencies only. This layer stays cached until Cargo.lock or one of
# the workspace manifests changes.
COPY --from=planner /app/recipe.json recipe.json
RUN RUST_TARGET=$(cat /tmp/rust_target) && \
    cargo chef cook --release --target $RUST_TARGET --recipe-path recipe.json

# Copy the workspace and build the server. Only this layer rebuilds when source
# changes. `--bin vuio` skips the generate_test_media helper binary.
#
# VUIO_CARGO_FLAGS is for trimming the image. The default build is the whole
# server, including the AC-3/E-AC-3/DTS decoders — the person whose television
# plays a film silently is not going to rebuild an image to fix it. An operator
# who knows their renderers and wants the ~6 MB of decoder out can pass, e.g.:
#
#   --build-arg VUIO_CARGO_FLAGS="--no-default-features \
#       --features casting,dashboard,diagnostics,mcp,mediainfo,metadata,web-ui"
ARG VUIO_CARGO_FLAGS=""
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN RUST_TARGET=$(cat /tmp/rust_target) && \
    cargo build --release --locked --target $RUST_TARGET --package vuio-cli --bin vuio $VUIO_CARGO_FLAGS && \
    cp target/$RUST_TARGET/release/vuio /tmp/vuio

# ---- Binary Stage ----
FROM scratch AS binary-source
COPY --from=builder /tmp/vuio /vuio

FROM scratch AS binary-prebuilt
ARG TARGETARCH
COPY docker-bin/vuio-${TARGETARCH} /vuio

FROM binary-${VUIO_BINARY} AS binary

# ---- Root Filesystem Stage ----
# The few files the server needs besides itself, made where there is a shell to
# make them. Nothing here depends on the CPU, so it runs on the build machine's
# own architecture and the arm64 image does not pay for emulation.
#
#   /tmp           world-writable: the configuration built from VUIO_* variables
#                  is written there, and so are SQLite's temporary files.
#   /config /data  the volumes, owned by the default user so a named volume
#                  starts out writable without the server's help.
#   /media         the default library mount point.
#   CA bundle      for HTTPS to the internet: the media info fetch, in builds
#                  that have it.
#   passwd, group  so the default user has a name in `ps` and a home.
FROM --platform=$BUILDPLATFORM alpine:latest AS rootfs
RUN apk add --no-cache ca-certificates && \
    mkdir -p /rootfs/app /rootfs/config /rootfs/data /rootfs/media /rootfs/tmp /rootfs/etc/ssl/certs && \
    cp /etc/ssl/certs/ca-certificates.crt /rootfs/etc/ssl/certs/ && \
    printf 'root:x:0:0:root:/root:/sbin/nologin\nvuio:x:1000:1000:VuIO:/config:/sbin/nologin\n' > /rootfs/etc/passwd && \
    printf 'root:x:0:\nvuio:x:1000:\n' > /rootfs/etc/group && \
    chown 1000:1000 /rootfs/config /rootfs/data && \
    chmod 1777 /rootfs/tmp

# ---- Final Stage ----
# Nothing but the static binary and the files above: no shell, no package
# manager, no libc. The server takes the old entrypoint script's place itself.
# Started as root with PUID/PGID set (the defaults below), it gives /config,
# /data and the index's directory to that user and group, then becomes them;
# started as anyone else (`docker run --user`, a pod's runAsUser) it simply runs.
FROM scratch

COPY --from=rootfs /rootfs/ /
# Copy the binary, compiled or prebuilt (see VUIO_BINARY at the top)
COPY --from=binary --chmod=0755 /vuio /app/vuio

# The user and group the server runs as. PUID=0 keeps it root.
ENV PUID=1000
ENV PGID=1000

# Every runtime, not only Docker, so the server reads its settings from the
# VUIO_* variables below under Kubernetes, Podman or containerd as well. Docker
# is detected anyway; the others are not.
ENV CONTAINER=1

# The management token in the /config volume. Configured from variables, the
# server's own configuration is a scratch file in /tmp, and the token would sit
# beside it and change whenever the container is recreated.
ENV VUIO_ADMIN_TOKEN_FILE=/config/admin.token

# Set default environment variables for configuration
ENV VUIO_PORT=8080
# The Svelte browser interface, on its own listener beside the main port, in
# builds with the web-ui feature. VUIO_WEB_UI=0 turns it off.
ENV VUIO_WEB_PORT=8090
ENV VUIO_BIND_INTERFACE=0.0.0.0
# Can be "Auto", "All", or a specific interface name e.g., "eth0"
ENV VUIO_SSDP_INTERFACE=Auto
ENV VUIO_SERVER_NAME=VuIO

# Expose ports for HTTP server (TCP), the web interface (TCP) and SSDP (UDP)
EXPOSE 8080/tcp
EXPOSE 8090/tcp
EXPOSE 1900/udp

WORKDIR /app
ENTRYPOINT ["/app/vuio"]
