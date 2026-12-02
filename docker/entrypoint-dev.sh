#!/bin/bash
set -e

MEDIA_MAX_UPLOAD_BYTES="${MEDIA_MAX_UPLOAD_BYTES:-52428800}"
if [[ ! "$MEDIA_MAX_UPLOAD_BYTES" =~ ^[0-9]+$ ]] || (( MEDIA_MAX_UPLOAD_BYTES < 1024 )); then
    echo "[entrypoint-dev] MEDIA_MAX_UPLOAD_BYTES must be an integer of at least 1024 bytes." >&2
    exit 1
fi
export MEDIA_MAX_UPLOAD_BYTES

puppetflow() {
    cargo run --quiet -- "$@"
}

if [[ "$*" == *"-- serve"* ]]; then
    if [[ ! -f bootstrap/nodal-compiler/compiler.mjs || ! -f bootstrap/nodal-compiler/catalog.json ]]; then
        echo "[entrypoint-dev] Building nodal compiler and catalog..."
        npm run build:nodal-compiler
    fi

    if [[ "${APP_AUTO_MIGRATE:-false}" == "true" ]]; then
        echo "[entrypoint-dev] Running migrations..."
        puppetflow migrate --force
    fi

    if [[ ! -e public/storage ]]; then
        echo "[entrypoint-dev] Linking public storage..."
        mkdir -p storage/app/public
        ln -s "$PWD/storage/app/public" public/storage
    fi

    echo "[entrypoint-dev] Bootstrapping environment license..."
    puppetflow license:bootstrap-env

    echo "[entrypoint-dev] Synchronizing entitlements..."
    puppetflow entitlements:sync-stale
fi

exec "$@"
