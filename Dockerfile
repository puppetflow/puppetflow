# ============================================================
# BASE: Debian + Node 20 + Chromium/ffmpeg runtime deps (shared by dev & prod)
# ============================================================

FROM debian:trixie-slim AS base

ENV DEBIAN_FRONTEND=noninteractive

# sqlite3 and postgresql-client load the schema dump when migrating a fresh database.
RUN apt-get update && apt-get install -y --no-install-recommends \
    curl openssl unzip zip tini sqlite3 postgresql-client \
    chromium fonts-liberation libappindicator3-1 libasound2 libatk-bridge2.0-0 \
    libdrm2 libgbm1 libgtk-3-0 libnss3 libx11-xcb1 libxcomposite1 \
    libxdamage1 libxrandr2 xdg-utils \
    ffmpeg \
    ca-certificates \
    && update-ca-certificates \
    && rm -rf /var/lib/apt/lists/*

ENV MEDIA_MAX_UPLOAD_BYTES=52428800

RUN curl -fsSL https://deb.nodesource.com/setup_20.x | bash - \
    && apt-get install -y nodejs \
    && rm -rf /var/lib/apt/lists/*

ENV PUPPETEER_SKIP_CHROMIUM_DOWNLOAD=true \
    PUPPETEER_EXECUTABLE_PATH=/usr/bin/chromium

WORKDIR /app

# ============================================================
# NODE DEPS (cached layer)
# ============================================================
FROM base AS node-deps

COPY package.json package-lock.json ./
RUN npm ci

FROM node-deps AS node-runtime-deps

RUN npm prune --omit=dev

# ============================================================
# FRONTEND BUILD (prod assets, nodal compiler, runtime header)
# ============================================================
FROM node-deps AS frontend-build

COPY . .
RUN npm run build

# ============================================================
# RUST TOOLCHAIN (pinned by rust-toolchain.toml)
# ============================================================
FROM rust:1.99-trixie AS rust-toolchain

WORKDIR /app
COPY rust-toolchain.toml ./
RUN rustup toolchain install

# ============================================================
# RUST BUILD (release binary; migrations and schema are embedded)
# ============================================================
FROM rust-toolchain AS rust-build

COPY Cargo.toml Cargo.lock build.rs ./
COPY database ./database
COPY src ./src

# The target directory lives in a cache mount, so the binary is copied out of it.
RUN --mount=type=cache,id=puppetflow-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=puppetflow-cargo-git,target=/usr/local/cargo/git \
    --mount=type=cache,id=puppetflow-cargo-target,target=/app/target,sharing=locked \
    cargo build --release --locked \
    && cp target/release/puppetflow /usr/local/bin/puppetflow

# ============================================================
# DEV: Rust toolchain + cargo-watch, source mounted by compose
# ============================================================
FROM base AS dev

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY --from=rust-toolchain /usr/local/rustup /usr/local/rustup
COPY --from=rust-toolchain /usr/local/cargo /usr/local/cargo
# Build output stays out of the mounted source so host and container builds never mix.
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH \
    CARGO_TARGET_DIR=/cargo/target \
    CARGO_BUILD_BUILD_DIR=/cargo/build

RUN --mount=type=cache,id=puppetflow-cargo-registry,target=/usr/local/cargo/registry \
    cargo install --locked cargo-watch

COPY package.json package-lock.json ./
RUN npm ci

COPY . .

COPY docker/entrypoint-dev.sh /entrypoint-dev.sh
RUN chmod +x /entrypoint-dev.sh

EXPOSE 8000 5173

ENTRYPOINT ["/usr/bin/tini", "--", "/entrypoint-dev.sh"]
CMD ["cargo", "watch", "-w", "src", "-w", "database", "-w", "Cargo.toml", "-w", "Cargo.lock", "-w", "build.rs", "-w", ".env", \
     "-x", "run -- serve --host=0.0.0.0 --port=8000"]

# ============================================================
# PROD: single Rust binary (runs as www-data)
# ============================================================
FROM base AS prod

COPY --from=rust-build /usr/local/bin/puppetflow /usr/local/bin/puppetflow

# Application files remain root-owned and read-only to the runtime user.
COPY main.js package.json version.txt LICENSE.md LICENSE_PROPRIETARY.md ./
COPY resources/views ./resources/views
COPY scripts ./scripts
COPY public ./public
COPY --from=node-runtime-deps /app/node_modules ./node_modules
COPY --from=frontend-build /app/public/build ./public/build
COPY --from=frontend-build /app/bootstrap/nodal-compiler ./bootstrap/nodal-compiler
# Includes node/sandbox/run-header.js regenerated from node/runtime/ by the frontend build.
COPY --from=frontend-build /app/node ./node

# The binary serves public/ as is: the PHP front controller must not be exposed.
RUN rm -f public/index.php public/.htaccess

# Writable dirs for the application
RUN mkdir -p storage/app/public storage/framework/cache storage/framework/sessions storage/framework/views storage/logs data && \
    ln -s /app/storage/app/public public/storage && \
    chown -R www-data:www-data storage data && \
    chmod -R 775 storage data

COPY docker/entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh

EXPOSE 8000

USER www-data

ENTRYPOINT ["/usr/bin/tini", "--", "/entrypoint.sh"]
CMD ["puppetflow", "serve", "--host=0.0.0.0", "--port=8000"]
