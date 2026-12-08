# Entorno para construir el paquete makios y la ISO de MakiOS.
FROM alpine:edge
RUN apk add --no-cache alpine-sdk alpine-conf abuild-rootbld git \
        cargo libvirt-dev nodejs npm webkit2gtk-4.1-dev \
        syslinux xorriso squashfs-tools grub grub-efi mtools dosfstools mkinitfs \
    && git clone --depth 1 --filter=blob:none --sparse https://gitlab.alpinelinux.org/alpine/aports.git /aports \
    && git -C /aports sparse-checkout set scripts
WORKDIR /work
