# MakiOS

Sistema operativo de escritorio basado en Alpine Linux y construido alrededor de la
virtualización (KVM/QEMU + libvirt). Plan y estado: [`docs/PLAN.md`](docs/PLAN.md).

## Estructura

| Ruta | Contenido |
|---|---|
| `makid/` | Servicio en Rust (axum + crate `virt`): API local sobre libvirt, proxy de consola VNC |
| `ui/` | Escritorio en React + TypeScript (Vite): selector de sistemas, sesiones, ventanas, pantalla completa, consola noVNC |
| `shell/` | `maki-shell`: visor WebKitGTK a pantalla completa que muestra el escritorio dentro de `cage` |
| `os/` | Distribución: paquete Alpine (`aports/makios`), servicios OpenRC, sesión gráfica y perfil de la ISO |
| `alpine/Dockerfile` | Imágenes Alpine: `dev` (toolchain musl) y `runtime` («MakiOS en contenedor») |
| `scripts/` | `dev-cargo.sh`, `run-container.sh` y `build-iso.sh` |

## Probarlo ya: MakiOS en contenedor

Requisitos: Docker y `/dev/kvm` (no hace falta instalar libvirt en el anfitrión).

```sh
scripts/run-container.sh                     # construye la imagen y arranca
MAKIOS_ISO_DIR=~/ISOs scripts/run-container.sh   # además monta tus ISOs (solo lectura)
```

Abre <http://localhost:7878>. Las ISOs también se pueden copiar dentro:
`docker cp archivo.iso makios:/var/lib/libvirt/isos/`.

- Logs: `docker logs -f makios`
- Parar: `docker rm -f makios` (las VMs y discos se conservan en los volúmenes `makios-libvirt` y `makios-libvirt-etc`)
- Tras cambiar código: `MAKIOS_REBUILD=1 scripts/run-container.sh`
- Argumentos extra de Docker: `MAKIOS_DOCKER_ARGS="-v /ruta/psu:/psu -e MAKID_POWER_SUPPLY_DIR=/psu"` (p. ej. para simular una batería)

El contenedor se ejecuta como `--privileged` porque libvirtd necesita gestionar
cgroups, redes y dispositivos. Úsalo solo en tu equipo de desarrollo.

## Uso del escritorio

| Atajo | Acción |
|---|---|
| `Ctrl+Alt+Espacio` (mantener Ctrl+Alt) | Conmutador de sistemas; suelta para cambiar, `Esc` cancela |
| `Ctrl+Alt+1…9` | Ir directamente al sistema N del selector |
| `Ctrl+Alt+0` | Volver al escritorio de MakiOS |
| `Ctrl+Alt+Intro` | Cambiar la sesión activa entre ventana y pantalla completa |
| `Ctrl+Alt+B` | Mostrar la barra superior en pantalla completa (también llevando el ratón al borde) |

Cada sistema tiene una política **al cambiar a otro**: seguir en ejecución, pausar, o
guardar en disco (libera CPU y RAM; al volver continúa donde estaba). Se configura en
*Administrar → Sesión*.

## ISO live de MakiOS

```sh
scripts/build-iso.sh        # ~15-20 min la primera vez; resultado en out/iso/
```

Construye el paquete `makios` (makid + interfaz + maki-shell + servicios), lo firma
con una clave propia (volumen `makios-keys`) y genera la ISO con `mkimage` de Alpine.
Al arrancar: libvirt, makid y el escritorio (`cage` + `maki-shell` en tty1) se inician
solos. Hay consolas de texto en tty2-tty6 (`root` sin contraseña en live).

En modo live todo vive en RAM (también los discos de las VMs). Para conservarlo,
pulsa **«Instalar en disco»** en la barra superior: eliges disco, nombre del equipo y
contraseña de root, confirmas escribiendo el disco (se borra entero) y, al terminar,
retiras el USB/ISO y reinicias desde el menú del sistema (⏻).

ISOs: *Administrar → Imágenes ISO…* (o el enlace del diálogo de crear VM): catálogo de
distribuciones con la última versión, descarga desde cualquier URL o copia desde un USB.

Red: el icono de la barra muestra el cable o el Wi-Fi; desde él se elige red, se
escribe la contraseña y se olvidan redes. En portátiles aparece la batería (porcentaje
dentro del icono y rayo al cargar).

Configuración del escritorio en `/etc/conf.d/makios-desktop`: distribución de teclado
(`MAKI_KEYMAP`, por defecto `es`) y zoom de la interfaz (`MAKI_SCALE`).

## Desarrollo

```sh
scripts/dev-cargo.sh test            # tests de makid (incluye ciclo de vida con el driver test:/// de libvirt)
scripts/dev-cargo.sh clippy --all-targets
scripts/dev-cargo.sh fmt

cd ui && npm install && npm run dev  # interfaz con recarga en caliente en http://localhost:5173
                                     # (usa como API el makid de http://127.0.0.1:7878; cámbialo con MAKID_URL)
```

## API de makid

| Método | Ruta | Descripción |
|---|---|---|
| GET | `/api/host` | Anfitrión: CPU, memoria, uso, KVM, versión de libvirt |
| GET | `/api/vms` | Lista de VMs con estado y uso de CPU |
| POST | `/api/vms` | Crear VM `{name, os, vcpus, memory_mib, disk_gib, iso_path?, start, uefi?, tpm?}` |
| GET / PATCH / DELETE | `/api/vms/{uuid}` | Detalle · cambiar `{vcpus, memory_mib}` (VM apagada) · eliminar (`?remove_disks=true`) |
| POST | `/api/vms/{uuid}/actions/{start\|shutdown\|destroy\|reboot\|reset\|pause\|resume\|save}` | Ciclo de vida (`save` = suspender a disco) |
| GET (WebSocket) | `/api/vms/{uuid}/console` | Pantalla VNC de la VM |
| GET | `/api/media` | ISOs disponibles |
| POST | `/api/vms/{uuid}/media` | Insertar (`{iso_path}`) o expulsar (`{iso_path: null}`) la ISO, también en caliente |
| GET | `/api/system` | Versión, nombre, live/instalado, UEFI, energía disponible |
| GET | `/api/system/disks` | Discos donde se puede instalar |
| GET / POST | `/api/system/install` | Estado y registro de la instalación · iniciarla `{disk, confirm, hostname, root_password}` (solo en live) |
| GET | `/api/system/battery` | Batería: porcentaje, cargando, enchufado, minutos restantes |
| GET | `/api/network` | Interfaces físicas (cable/Wi-Fi, IP) y estado del Wi-Fi |
| GET / POST | `/api/network/wifi/networks` · `scan` · `connect` · `disconnect` · `forget` · `power` | Gestión del Wi-Fi (iwd) |
| POST | `/api/system/power` | `{action: reboot\|poweroff}` (solo en MakiOS real: `MAKID_POWER=1`) |
| GET | `/api/sessions` | Sesiones: sistema activo, modo de visualización, política al salir, abiertas |
| POST | `/api/sessions/{uuid}/activate` · `/api/sessions/home` · `/api/sessions/{uuid}/close` | Cambiar de sistema · volver al escritorio · cerrar pantalla |
| PATCH | `/api/sessions/{uuid}` | `{display_mode: window\|fullscreen, on_leave: keep\|pause\|save}` |

Seguridad: escucha solo en `127.0.0.1`; valida la cabecera `Host` (contra DNS
rebinding) y el `Origin` (contra el secuestro del WebSocket); además, las peticiones
que modifican algo deben llevar `X-Maki-Request: 1` (contra CSRF).

Configuración por variables `MAKID_*`: ver `os/files/makid.confd`.
