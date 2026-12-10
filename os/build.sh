#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Se ejecuta DENTRO del contenedor constructor (ver scripts/build-iso.sh).
#   /src  : el repositorio (solo lectura)
#   /out  : resultados (repositorio apk e ISO)
#   /keys : clave de firma del repositorio (persistente)
set -eu
VERSION=$(sed -n 's/^pkgver=//p' /src/os/aports/makios/APKBUILD)
ARCH=x86_64
EDGE=https://dl-cdn.alpinelinux.org/alpine/edge

echo "==> Clave de firma"
if ! ls /keys/makios-*.rsa >/dev/null 2>&1; then
    openssl genrsa -out /keys/makios-$(date +%Y%m%d).rsa 4096 2>/dev/null
    openssl rsa -in /keys/makios-*.rsa -pubout -out "$(ls /keys/makios-*.rsa).pub" 2>/dev/null
fi
KEY=$(ls /keys/makios-*.rsa | head -1)
cp "$KEY.pub" /etc/apk/keys/
mkdir -p ~/.abuild
printf "PACKAGER_PRIVKEY=\"%s\"\nPACKAGER=\"MakiOS Project <dev@makios.invalid>\"\n" "$KEY" > ~/.abuild/abuild.conf

APK=/out/repo/work/$ARCH/makios-$VERSION-r0.apk
if [ -f "$APK" ] && [ "${MAKIOS_REBUILD_PKG:-0}" != 1 ]; then
    echo "==> Paquete makios $VERSION ya construido (MAKIOS_REBUILD_PKG=1 para rehacerlo)"
else
echo "==> Paquete makios $VERSION"
rm -rf /work/aport && mkdir -p /work/aport
cp /src/os/aports/makios/* /work/aport/
tar -C /src --transform "s,^\.,makios-$VERSION," \
    --exclude=./makid/target --exclude=./ui/node_modules --exclude=./ui/dist --exclude=./.git --exclude=./out \
    -czf /work/aport/makios-$VERSION.tar.gz .
cd /work/aport
abuild -F checksum
rm -f "$APK"
abuild -F -r -P /out/repo -s /work/src
fi

echo "==> ISO"
mkdir -p /out/iso
cp /src/os/iso/mkimg.makios.sh /src/os/iso/genapkovl-makios.sh /aports/scripts/
# mkimage usa "apk --usermode": debe ejecutarse sin privilegios.
id builder >/dev/null 2>&1 || adduser -D builder
rm -rf /work/iso-tmp && mkdir -p /work/iso-tmp
chown -R builder /work/iso-tmp /out/iso
# La clave firma el modloop y se instala en la imagen.
mkdir -p /home/builder/.abuild
cp "$KEY" "$KEY.pub" /home/builder/.abuild/
BKEY=/home/builder/.abuild/$(basename "$KEY")
printf 'PACKAGER_PRIVKEY="%s"\n' "$BKEY" > /home/builder/.abuild/abuild.conf
chown -R builder /home/builder/.abuild
su builder -s /bin/sh -c "cd /aports/scripts && PACKAGER_PRIVKEY=$BKEY sh ./mkimage.sh \
    --tag edge --arch $ARCH --profile makios --hostkeys \
    --outdir /out/iso --workdir /work/iso-tmp \
    --repository /out/repo/work \
    --repository $EDGE/main --repository $EDGE/community"
mv -f /out/iso/alpine-makios-edge-$ARCH.iso /out/iso/makios-$VERSION-$ARCH.iso
ls -lh /out/iso
