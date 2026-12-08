# MakiOS — imágenes Alpine.
#
#   dev      : toolchain Rust (musl) + libvirt-dev, para compilar y probar makid.
#   runtime  : "MakiOS en contenedor": libvirtd + QEMU/KVM + makid + interfaz.
#
# Construir desde la raíz del repositorio:
#   docker build -f alpine/Dockerfile --target runtime -t makios:dev .

ARG ALPINE=alpine:edge

# ---------------------------------------------------------------- dev
FROM ${ALPINE} AS dev
RUN apk add --no-cache rust cargo rust-clippy rustfmt libvirt-dev pkgconf build-base
WORKDIR /src

# ---------------------------------------------------------------- makid
FROM dev AS makid-build
COPY makid/ /src/makid/
RUN --mount=type=cache,target=/root/.cargo/registry \
    --mount=type=cache,target=/src/makid/target \
    cd makid && cargo build --release --locked && cp target/release/makid /usr/local/bin/makid

# ---------------------------------------------------------------- ui
FROM ${ALPINE} AS ui-build
RUN apk add --no-cache nodejs npm
WORKDIR /src/ui
COPY ui/package.json ui/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY ui/ ./
RUN npm run build

# ---------------------------------------------------------------- runtime
FROM ${ALPINE} AS runtime
RUN apk add --no-cache \
      libvirt-daemon libvirt-qemu qemu-system-x86_64 qemu-img qemu-hw-display-virtio-vga \
      qemu-hw-display-virtio-gpu qemu-hw-usb-host \
      libvirt-client dnsmasq iptables nftables dbus tini ovmf swtpm hwdata-pci hwdata-usb curl \
    && mkdir -p /var/lib/libvirt/isos /var/lib/libvirt/images
COPY --from=makid-build /usr/local/bin/makid /usr/bin/makid
COPY --from=ui-build /src/ui/dist /usr/share/makios/ui
COPY alpine/container-entrypoint.sh /usr/local/bin/makios-entrypoint
ENV MAKID_LISTEN=0.0.0.0:7878 \
    MAKID_UI_DIR=/usr/share/makios/ui \
    MAKID_LIBVIRT_URI=qemu:///system \
    MAKID_STATE_DIR=/var/lib/libvirt/makios \
    MAKID_USB_DIRS=/usb
EXPOSE 7878
VOLUME ["/var/lib/libvirt", "/etc/libvirt"]
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/makios-entrypoint"]
