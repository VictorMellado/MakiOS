#!/bin/sh -e
# SPDX-License-Identifier: GPL-3.0-or-later
# Genera el overlay de configuración (apkovl) de la ISO live de MakiOS.
HOSTNAME="$1"
if [ -z "$HOSTNAME" ]; then
	echo "uso: $0 hostname"
	exit 1
fi

cleanup() { rm -rf "$tmp"; }
makefile() {
	OWNER="$1" PERMS="$2" FILENAME="$3"
	cat > "$FILENAME"
	chown "$OWNER" "$FILENAME"
	chmod "$PERMS" "$FILENAME"
}
rc_add() {
	mkdir -p "$tmp"/etc/runlevels/"$2"
	ln -sf /etc/init.d/"$1" "$tmp"/etc/runlevels/"$2"/"$1"
}

tmp="$(mktemp -d)"
trap cleanup EXIT

mkdir -p "$tmp"/etc/network "$tmp"/etc/apk/keys
makefile root:root 0644 "$tmp"/etc/hostname <<EOF
$HOSTNAME
EOF

makefile root:root 0644 "$tmp"/etc/network/interfaces <<EOF
auto lo
iface lo inet loopback
EOF
# El resto de interfaces (cable) las configura dhcpcd automáticamente.

# Paquetes instalados al arrancar (desde el repositorio de la propia ISO).
# Sin firmware: en el live lo aporta el modloop (comprimido, leído del USB, sin
# ocupar RAM); el instalador añade al sistema instalado el que necesite el equipo.
makefile root:root 0644 "$tmp"/etc/apk/world <<EOF
alpine-base
makios
eudev
udev-init-scripts
udev-init-scripts-openrc
seatd-openrc
dbus-openrc
libvirt-daemon-openrc
mesa-dri-gallium
mesa-egl
mesa-gbm
font-dejavu
dhcpcd
dhcpcd-openrc
iwd
iwd-openrc
wlr-randr
EOF

# Clave pública del repositorio de MakiOS (para futuras actualizaciones).
cp /etc/apk/keys/makios*.pub "$tmp"/etc/apk/keys/ 2>/dev/null || true

# tty1 queda para el escritorio gráfico; consolas de texto en tty2 y tty3
# (pocas a propósito: todo lo que no usa MakiOS queda para las VMs).
makefile root:root 0644 "$tmp"/etc/inittab <<EOF
::sysinit:/sbin/openrc sysinit
::sysinit:/sbin/openrc boot
::wait:/sbin/openrc default
tty2::respawn:/sbin/getty 38400 tty2
tty3::respawn:/sbin/getty 38400 tty3
::ctrlaltdel:/sbin/reboot
::shutdown:/sbin/openrc shutdown
EOF

makefile root:root 0644 "$tmp"/etc/motd <<EOF
Bienvenido a MakiOS (live).
El escritorio está en tty1 (Ctrl+Alt+F1); consolas de texto en tty2 y tty3. Registro: /var/log/makid.log y /var/log/makios-desktop.log
EOF

rc_add devfs sysinit
# cgroups v2: prioridades de CPU y límites de las VMs (perfiles de recursos).
rc_add cgroups sysinit
rc_add modloop sysinit
rc_add dmesg sysinit
rc_add udev sysinit
rc_add udev-trigger sysinit
rc_add udev-settle sysinit

rc_add hwclock boot
rc_add modules boot
rc_add sysctl boot
rc_add hostname boot
rc_add bootmisc boot
rc_add syslog boot
rc_add networking boot

rc_add dhcpcd default
rc_add iwd default
rc_add dbus default
rc_add seatd default
rc_add virtlogd default
rc_add libvirtd default
rc_add makid default
rc_add makios-desktop default

rc_add mount-ro shutdown
rc_add killprocs shutdown
rc_add savecache shutdown

tar -c -C "$tmp" etc | gzip -9n > "$HOSTNAME".apkovl.tar.gz
