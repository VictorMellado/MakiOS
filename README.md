# MakiOS

**MakiOS** es un sistema operativo de escritorio basado en **Alpine Linux** y construido
alrededor de la virtualización. En lugar de un escritorio convencional con una aplicación
para máquinas virtuales, el escritorio *son* tus sistemas: Windows, Linux u otros, cada uno
en su VM (KVM/QEMU + libvirt), con cambio instantáneo entre ellos y un **modo rendimiento**
que le da a una VM el equipo entero —todos los núcleos, casi toda la RAM y una GPU
dedicada— para acercarse al rendimiento nativo.

> Estado: **versión 0.6.0, en desarrollo.** Niveles 1 a 3 del plan completados y probados en
> máquinas virtuales; pendiente de validación en hardware real. Plan y estado detallado en
> [`docs/PLAN.md`](docs/PLAN.md); evaluación de rendimiento en
> [`docs/EVALUACION.md`](docs/EVALUACION.md).

## Características

- **Selector de sistemas** como pantalla de inicio, dock de sesiones abiertas y conmutador
  rápido con atajos de teclado.
- **Modos de visualización:** ventanas movibles y redimensionables, o pantalla completa con una
  barra que aparece en el borde superior. La resolución del invitado sigue al tamaño de la
  ventana (según el sistema invitado, ver limitaciones).
- **Políticas al cambiar de sistema:** seguir en ejecución, pausar, o guardar en disco y liberar
  CPU y RAM (al volver, continúa donde estaba).
- **Perfiles de recursos por VM:**
  - *Estático*: CPU y RAM fijas, con núcleos dedicados opcionales.
  - *Dinámico*: la RAM sigue el uso real (balloon) y el sistema en uso recibe más CPU.
- **Modo rendimiento:** la VM arranca con todos los núcleos (topología de un zócalo), casi toda
  la RAM libre y las GPUs que elijas (VFIO). Las demás VMs se guardan en disco y vuelven al
  apagarla; con GPU propia, teclado y ratón pasan a la VM (**Ctrl izquierdo + Ctrl derecho**
  los alterna). Puede ocupar una pantalla concreta o todas.
- **Dispositivos del equipo:** GPUs y otros PCI (grupos IOMMU) y USB asignables a una VM, con
  protecciones (GPU que usa MakiOS, teclados y ratones).
- **Imágenes ISO:** catálogo de distribuciones que descarga siempre la última versión (Ubuntu,
  Fedora, Linux Mint, Debian, Arch, Alpine), descarga desde cualquier URL e importación
  desde USB.
- **UEFI, arranque seguro y TPM 2.0** (requisitos de Windows 11).
- **Sistema completo:** ISO live, instalador gráfico en disco (BIOS y UEFI), Wi-Fi (iwd), red por
  cable automática, batería en portátiles, menú de apagado y reinicio.

## Probarlo

### En un equipo (USB)

1. Descarga o construye la ISO (`scripts/build-iso.sh`, ver abajo) y grábala en un USB.
   **Se borra todo el USB.**
   ```sh
   sudo dd if=out/iso/makios-0.6.0-x86_64.iso of=/dev/sdX bs=4M conv=fsync status=progress
   ```
2. En la BIOS/UEFI del equipo: activa la virtualización (**Intel VT-x / AMD-V**) y, para dar
   GPUs a las VMs, el **IOMMU** (Intel VT-d / AMD-Vi). Desactiva el arranque seguro del
   equipo: MakiOS no está firmado para él.
3. Arranca desde el USB. En un minuto aproximadamente aparece el escritorio en modo
   **LIVE**: todo vive en la RAM y se pierde al apagar.
4. Para instalarlo, pulsa **«Instalar en disco»** en la barra superior: eliges disco, nombre
   del equipo y contraseña de root, y confirmas escribiendo el nombre del disco (**se borra
   entero**). Al terminar, retira el USB y pulsa «Reiniciar ahora».

Consolas de texto en **Ctrl+Alt+F2** y **F3** (en el live, `root` sin contraseña). Registros
en `/var/log/makid.log` y `/var/log/makios-desktop.log`.

### En contenedor (desarrollo, sin instalar nada)

Requisitos: Docker y `/dev/kvm`. Arranca libvirt, QEMU, makid y la interfaz en un contenedor
Alpine:

```sh
scripts/run-container.sh                         # construye la imagen y arranca
MAKIOS_ISO_DIR=~/ISOs scripts/run-container.sh   # además monta tus ISOs (solo lectura)
```

Abre <http://localhost:7878>.

- Registros: `docker logs -f makios`.
- Parar: `docker rm -f makios`. Las VMs y los discos se conservan en los volúmenes
  `makios-libvirt` y `makios-libvirt-etc`.
- Tras cambiar el código: `MAKIOS_REBUILD=1 scripts/run-container.sh`.
- Argumentos extra de Docker: `MAKIOS_DOCKER_ARGS="..."`, por ejemplo para simular una
  batería con `-v /ruta:/psu -e MAKID_POWER_SUPPLY_DIR=/psu`.

El contenedor se ejecuta como `--privileged` porque libvirtd gestiona cgroups, redes y
dispositivos: úsalo solo en tu equipo de desarrollo. En el contenedor no hay prioridades de
CPU (cgroups) ni apagado o reinicio del anfitrión.

## Uso

| Atajo | Acción |
|---|---|
| `Ctrl+Alt+Espacio` (mantén Ctrl+Alt) | Conmutador de sistemas; suelta para cambiar, `Esc` cancela |
| `Ctrl+Alt+1…9` | Ir al sistema N del selector |
| `Ctrl+Alt+0` | Volver al escritorio de MakiOS |
| `Ctrl+Alt+Intro` | Ventana ⇄ pantalla completa |
| `Ctrl+Alt+B` | Mostrar la barra en pantalla completa (o lleva el ratón al borde superior) |
| `Ctrl izq.` + `Ctrl der.` | Con GPU propia en modo rendimiento: teclado y ratón entre la VM y MakiOS |

- **ISOs:** *Administrar → Imágenes ISO…*, o el enlace del diálogo de crear VM.
- **Perfil, rendimiento y dispositivos:** *Administrar → (VM) → Perfil y rendimiento /
  Dispositivos del equipo*.
- **Red:** el icono de la barra (cable o Wi-Fi: elegir red, contraseña, olvidar).
- **Batería:** en portátiles, el porcentaje aparece dentro del icono y un rayo indica que está
  cargando.
- **Configuración del escritorio** en `/etc/conf.d/makios-desktop`: distribución de teclado
  (`MAKI_KEYMAP`, por defecto `es`), zoom (`MAKI_SCALE`) y memoria máxima de la interfaz
  (`MAKI_WEB_MEMORY_MB`, por defecto 384). El servicio `makid` se configura en
  `/etc/conf.d/makid`.

## Arquitectura

```
┌──────────────────────────────────────────────────────────────────┐
│ cage (compositor Wayland kiosco) ── maki-shell (WebKitGTK)       │  Desktop Manager
│   └─ ui: React + TypeScript · noVNC                              │
└───────────────▲──────────────────────────────────────────────────┘
                │ HTTP/JSON + WebSocket, solo 127.0.0.1
┌───────────────┴──────────────────────────────────────────────────┐
│ makid (Rust, axum)                                               │
│  libvirt · sesiones · motor de recursos · modo rendimiento ·     │
│  dispositivos · imágenes ISO · red (iwd/D-Bus) · sistema         │
└───────────────▲──────────────────────────────────────────────────┘
                │ API de libvirt (qemu:///system)
      libvirtd ── QEMU/KVM ── VFIO          Alpine Linux · OpenRC · musl
```

## Estructura del repositorio

| Ruta | Contenido |
|---|---|
| `makid/` | Servicio en Rust: API local sobre libvirt, sesiones, motor de recursos (`resources.rs`, `engine.rs`), modo rendimiento (`performance.rs`), dispositivos, imágenes, red, batería, instalador y proxy VNC |
| `ui/` | Escritorio en React + TypeScript (Vite) |
| `shell/` | `maki-shell`: visor WebKitGTK a pantalla completa para `cage` |
| `os/` | Distribución: paquete Alpine (`aports/makios`), servicios OpenRC, sesión gráfica, instalador y perfil de la ISO (`iso/`) |
| `alpine/` | Imágenes Docker: `dev` (compilación musl) y `runtime` («MakiOS en contenedor») |
| `scripts/` | `run-container.sh`, `build-iso.sh`, `dev-cargo.sh`, `eval-resources.sh`, `vmtype.py` |
| `docs/` | Plan por niveles, estado y evaluación |

## Compilar la ISO

```sh
scripts/build-iso.sh                       # resultado: out/iso/makios-<versión>-x86_64.iso
MAKIOS_REBUILD_PKG=1 scripts/build-iso.sh  # fuerza recompilar el paquete makios
```

Todo se hace en contenedores Alpine (no necesita Alpine en el equipo):
- compila makid (Rust), la interfaz (Node) y maki-shell (C);
- empaqueta todo como `makios` y lo firma con una clave propia, guardada en el volumen
  Docker `makios-keys` (consérvalo para firmar las actualizaciones);
- genera la ISO con `mkimage` de Alpine.

La primera vez tarda unos 15-20 minutos.

## Desarrollo

```sh
scripts/dev-cargo.sh test                  # tests de makid (en Alpine/musl, con el driver test:/// de libvirt)
scripts/dev-cargo.sh clippy --all-targets
scripts/dev-cargo.sh fmt

cd ui && npm install && npm run dev        # interfaz con recarga en caliente: http://localhost:5173
                                           # (API: makid en http://127.0.0.1:7878; cámbialo con MAKID_URL)

scripts/eval-resources.sh                  # evaluación de perfiles y modo rendimiento (contenedor)
```

## API de makid

Escucha solo en `127.0.0.1:7878`. Las peticiones que modifican algo llevan la cabecera
`X-Maki-Request: 1`.

| Método | Ruta | Descripción |
|---|---|---|
| GET | `/api/host` | CPU, memoria, uso, KVM, versión de libvirt |
| GET · POST | `/api/vms` | Listar · crear `{name, os, vcpus, memory_mib, disk_gib, iso_path?, start, uefi?, tpm?}` |
| GET · PATCH · DELETE | `/api/vms/{uuid}` | Detalle · `{vcpus, memory_mib}` (apagada) · eliminar (`?remove_disks=true`) |
| POST | `/api/vms/{uuid}/actions/{start\|shutdown\|destroy\|reboot\|reset\|pause\|resume\|save}` | Ciclo de vida |
| GET (WebSocket) | `/api/vms/{uuid}/console` | Pantalla VNC |
| POST | `/api/vms/{uuid}/media` | Insertar `{iso_path}` o expulsar `{iso_path: null}` la ISO |
| GET · PUT | `/api/vms/{uuid}/resources` | Política: `{profile, dedicated_cpus, min_memory_mib, performance, perf_gpus, perf_screen}` |
| POST | `/api/vms/{uuid}/devices` · `/devices/remove` | Asignar o quitar `{type: pci, address}` / `{type: usb, vendor_id, product_id}` (`force` para confirmar) |
| GET | `/api/resources` | Estado del motor de recursos y del modo rendimiento |
| GET | `/api/host/devices` · `/api/displays` | Dispositivos PCI/USB · pantallas del escritorio |
| GET · POST | `/api/sessions` · `/{uuid}/activate` · `/home` · `/{uuid}/close` · PATCH `/{uuid}` | Sesiones |
| GET · POST | `/api/media` · `/api/media/catalog` · `/api/media/downloads` (`/clear`, `/{id}/cancel`) | ISOs, catálogo y descargas |
| GET · POST | `/api/media/usb` · `/usb/import` · `/usb/eject` · `/api/media/delete` | ISOs desde USB, borrar |
| GET · POST | `/api/system` · `/disks` · `/install` · `/power` · `/battery` | Sistema, instalador, energía, batería |
| GET · POST | `/api/network` · `/network/wifi/{networks,scan,connect,disconnect,forget,power}` | Red y Wi-Fi |

**Seguridad.** makid rechaza:
- peticiones con un `Host` que no sea local (protege frente a *DNS rebinding*);
- WebSockets con un `Origin` distinto (protege frente al secuestro de la consola);
- cambios sin `X-Maki-Request` (protege frente a CSRF).

Las contraseñas (root del instalador, Wi-Fi) se pasan por la entrada estándar o por D-Bus,
nunca en la línea de órdenes.

## Limitaciones conocidas

- **Nunca se ha arrancado en hardware real:** solo en VMs.
  - Pendiente de probar: GPU passthrough (no hay equipo de pruebas con IOMMU y dos GPUs),
    Wi-Fi con tarjetas reales y gráficas NVIDIA (solo driver libre).
- **Resolución:** la VM arranca a la resolución de la ventana si su pantalla está abierta
  mientras arranca. Al redimensionar en caliente:
  - en invitados Linux con `virtio-gpu`, el cambio llega con un paso de retraso (limitación
    del kernel invitado);
  - en Windows hace falta el driver virtio-win.
  - La solución completa (agente SPICE) está pendiente.
- **«Todas las pantallas»** sin GPU propia se presenta a la VM como un único monitor grande.
- **Modo live:** todo vive en RAM, incluidas las ISOs descargadas y los discos de las VMs.
- Las consolas de texto usan teclado estadounidense; el escritorio, el configurado.

## Licencia

Pendiente de elegir. Los metadatos de los paquetes (`makid/Cargo.toml`,
`os/aports/makios/APKBUILD`) declaran provisionalmente `GPL-3.0-or-later`.
