#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Construye el paquete makios y la ISO live de MakiOS en un contenedor Alpine.
# Resultado: out/iso/makios-*.iso   (repositorio apk firmado en out/repo)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$ROOT/out"
docker build -f "$ROOT/os/Dockerfile.builder" -t makios-builder "$ROOT/os"
docker volume create makios-keys >/dev/null
exec docker run --rm \
    -v "$ROOT:/src:ro" -v "$ROOT/out:/out" -v makios-keys:/keys \
    -v makios-cargo:/root/.cargo \
    -e MAKIOS_REBUILD_PKG="${MAKIOS_REBUILD_PKG:-0}" \
    makios-builder sh /src/os/build.sh
