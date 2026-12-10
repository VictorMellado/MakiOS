#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Arranca los servicios mínimos de MakiOS dentro del contenedor de pruebas.
set -eu

mkdir -p /run/libvirt /var/lib/libvirt/isos /var/lib/libvirt/images /run/dbus
dbus-daemon --system --fork 2>/dev/null || true
virtlogd -d
libvirtd -d

# Espera a que libvirtd acepte conexiones.
for _ in $(seq 1 50); do
    [ -S /run/libvirt/libvirt-sock ] && break
    sleep 0.2
done

# Red NAT por defecto (si el paquete la trae y el contenedor lo permite).
if virsh -c qemu:///system net-info default >/dev/null 2>&1; then
    virsh -c qemu:///system net-autostart default >/dev/null 2>&1 || true
    if ! virsh -c qemu:///system net-info default | grep -Eq '^Active:\s+yes'; then
        virsh -c qemu:///system net-start default >/dev/null 2>&1 || \
            echo "aviso: no se pudo iniciar la red 'default'; las VMs usarán red de usuario"
    fi
fi

exec /usr/bin/makid
