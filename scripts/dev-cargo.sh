#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Ejecuta cargo dentro del contenedor Alpine de desarrollo (musl + libvirt-dev).
# Uso: scripts/dev-cargo.sh test | build --release | clippy ...
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
docker image inspect makios-dev >/dev/null 2>&1 || \
    docker build -f "$ROOT/alpine/Dockerfile" --target dev -t makios-dev "$ROOT"
exec docker run --rm -t \
    -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME=/cargo \
    -v makios-cargo:/cargo \
    -v "$ROOT/makid:/src/makid" -w /src/makid \
    makios-dev cargo "$@"
