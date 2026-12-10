#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Arranca "MakiOS en contenedor": libvirtd + QEMU/KVM + makid + interfaz (Alpine).
#
#   scripts/run-container.sh            # construye (si hace falta) y arranca
#   MAKIOS_ISO_DIR=~/ISOs scripts/run-container.sh   # monta tus ISOs (solo lectura)
#
# Interfaz: http://localhost:7878
# Parar:    docker rm -f makios       (VMs y discos persisten en los volúmenes makios-libvirt*)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
IMAGE=${MAKIOS_IMAGE:-makios:dev}
PORT=${MAKIOS_PORT:-7878}

if [ "${MAKIOS_REBUILD:-0}" = 1 ] || ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
    docker build -f "$ROOT/alpine/Dockerfile" --target runtime -t "$IMAGE" "$ROOT"
fi

[ -e /dev/kvm ] || echo "aviso: /dev/kvm no existe; las VMs se emularán (muy lento)" >&2

set -- --name makios -d --privileged --cgroupns=host \
    -p "127.0.0.1:$PORT:7878" \
    -v makios-libvirt:/var/lib/libvirt \
    -v makios-libvirt-etc:/etc/libvirt \
    -e MAKID_ISO_DIRS=/var/lib/libvirt/isos,/isos
[ -e /dev/kvm ] && set -- "$@" --device /dev/kvm
[ -n "${MAKIOS_ISO_DIR:-}" ] && set -- "$@" -v "$MAKIOS_ISO_DIR:/isos:ro"
# Argumentos extra para docker run (p. ej. montar un sysfs de batería simulado).
# shellcheck disable=SC2086
[ -n "${MAKIOS_DOCKER_ARGS:-}" ] && set -- "$@" $MAKIOS_DOCKER_ARGS

docker rm -f makios >/dev/null 2>&1 || true
docker run "$@" "$IMAGE"
echo "MakiOS en marcha: http://localhost:$PORT   (logs: docker logs -f makios)"
