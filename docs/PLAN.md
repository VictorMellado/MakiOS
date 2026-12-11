# MakiOS — Plan de desarrollo

Especificación de referencia: `MakiOS-PlataformaDeVirtualizacion.md` (documento de objetivos).

## Arquitectura

```
┌──────────────────────────────────────────────────────────────┐
│  maki-ui (React + TypeScript)                                │
│  Panel de VMs · creación · consola (noVNC) · recursos        │
└───────────────▲──────────────────────────────────────────────┘
                │ HTTP/JSON + WebSocket (127.0.0.1)
┌───────────────┴──────────────────────────────────────────────┐
│  makid (Rust, axum)                                          │
│  ├─ libvirt   : integración (crate `virt`)                   │
│  ├─ session   : Session Manager            (Nivel 2)         │
│  ├─ profiles  : perfiles estático/dinámico (Nivel 3)         │
│  └─ console   : proxy WebSocket → VNC de la VM               │
└───────────────▲──────────────────────────────────────────────┘
                │ API libvirt (qemu:///system)
        libvirtd ─── QEMU/KVM ─── /dev/kvm
                     Alpine Linux (OpenRC, musl)
```

Desktop Manager (Nivel 2): compositor Wayland `cage` en modo kiosco que
abre `maki-ui` a pantalla completa en un webview (WebKitGTK / Tauri).

## Entorno de desarrollo

| Pieza | Dónde |
|---|---|
| Edición de código | CachyOS (anfitrión) |
| Compilación para Alpine (musl) | Contenedor `alpine:edge` (Docker) |
| Pruebas rápidas de integración | Contenedor Alpine *privilegiado* con `/dev/kvm`, libvirtd y makid ("MakiOS en contenedor") |
| Pruebas de sistema (OpenRC, kiosco) | VM Alpine con virtualización anidada (requiere libvirt en el anfitrión) |
| GPU passthrough / modo rendimiento | Hardware real (USB / partición) |

## Fases

### Nivel 1 — Prueba de concepto
- [x] Repositorio y estructura del monorepo
- [x] `makid`: conexión a libvirt, info del anfitrión
- [x] `makid`: listar / consultar VMs (estado, vCPU, RAM, tiempo de CPU)
- [x] `makid`: crear VM (disco qcow2 en pool `default`, ISO opcional, VNC)
- [x] `makid`: iniciar, apagar, forzar apagado, reiniciar, pausar, reanudar, eliminar
- [x] `maki-ui`: panel básico con recursos del anfitrión y lista de VMs
- [x] `maki-ui`: formulario de creación y acciones de ciclo de vida
- [x] Imagen Docker Alpine (build musl + runtime con libvirt/QEMU)
- [x] Servicio OpenRC para `makid`
- [x] Consola de la VM en el navegador (proxy WebSocket→VNC + noVNC) — adelanto del Nivel 2
- [x] Edición de vCPU/RAM con la VM apagada — adelanto del Nivel 2
- [ ] Script para crear la VM Alpine de pruebas de sistema (requiere libvirt en el anfitrión)

**Verificado (2026-12-08)** en el contenedor Alpine edge (libvirt 12.9, QEMU 11.1, KVM):
crear → arrancar un ISO de Alpine → consola con teclado en el navegador → pausar/reanudar/
reiniciar/forzar apagado → cambiar recursos → eliminar con disco. Tests de makid: 6/6.

Limitaciones conocidas:
- «Apagar» envía ACPI: si el invitado no lo atiende (p. ej. el ISO live de Alpine), sigue encendido; usar «Forzar apagado».
- ~~Windows 11 necesita UEFI + TPM (swtpm)~~ → resuelto en el Nivel 2.
- Sin autenticación de usuario: la API confía en cualquiera con acceso a `127.0.0.1` del equipo.

### Nivel 2 — Integración con el sistema
- [x] Session Manager en makid (`/api/sessions`): sesión = VM + modo de visualización + política al salir; persistido en `sessions.json`
- [x] Políticas de cambio: seguir en ejecución / pausar / guardar en disco (managed save) y restaurar al volver
- [x] Selector de sistemas (pantalla de inicio) y dock de sesiones abiertas
- [x] Cambio rápido: `Ctrl+Alt+Espacio` (conmutador), `Ctrl+Alt+1…9`, `Ctrl+Alt+0` (escritorio), `Ctrl+Alt+Intro` (ventana ⇄ pantalla completa), `Ctrl+Alt+B` (barra)
- [x] Modos de visualización: ventanas movibles/redimensionables y pantalla completa con barra en el borde superior; transiciones animadas
- [x] Pantallas persistentes con reconexión automática (cambio instantáneo entre sesiones)
- [x] Edición de CPU/RAM desde la UI
- [x] UEFI + arranque seguro + TPM 2.0 (requisitos de Windows 11)
- [x] `maki-shell`: visor WebKitGTK propio a pantalla completa (navegación bloqueada al origen de la UI)
- [x] Desktop Manager: servicio OpenRC `makios-desktop` (cage + maki-shell como usuario `maki`, vía seatd)
- [x] Paquete Alpine `makios` (APKBUILD) y repositorio firmado
- [x] ISO live de MakiOS con `mkimage` (perfil + overlay de configuración)
- [x] Instalación en disco desde el escritorio: asistente (disco, nombre, contraseña de root, confirmación escribiendo el disco) → `makid` → `/usr/libexec/makios/install` (sobre `setup-disk -m sys`), con progreso en vivo
- [x] Expulsar / cambiar la ISO de una VM (también en caliente)
- [x] Menú del sistema: versión, live/instalado, BIOS/UEFI, reiniciar y apagar
- [x] Red automática en todas las interfaces de cable (`dhcpcd`)
- [ ] Modo integrado (aplicaciones del invitado en el escritorio) → Nivel 4

**Verificado (2026-12-08):**
- Escritorio en el navegador: selector, ventanas, pantalla completa, barra superior, conmutador (Ctrl+Alt+Espacio),
  atajos Ctrl+Alt+1…9 / 0 / Intro, y la política «guardar en disco» con VMs reales (guardar 1,6 s, restaurar 0,25 s,
  la pantalla se reconecta sola).
- VM con UEFI + arranque seguro + TPM 2.0 arranca (firmware TianoCore + swtpm).
- ISO live arrancada como VM: escritorio en tty1, KVM anidado, creación y apertura de VMs dentro.
- **Instalación completa** en una VM (BIOS, disco virtual de 12 GB): instalar desde el escritorio (~30 s) →
  expulsar ISO → «Reiniciar ahora» → arranca desde disco («instalado · BIOS»), con menos RAM usada; una VM creada
  en el sistema instalado sigue ahí tras reiniciar.
- **Instalación con UEFI** (GRUB EFI) en otra VM: mismo flujo → «instalado · UEFI».

**Nivel 2: completado.** Pendiente conocido, sin bloquear el Nivel 3:
- Hardware real sin probar (GPU, red Wi-Fi —no hay gestor Wi-Fi—, teclados no españoles/ingleses).
- Los atajos los captura la instancia de MakiOS más externa (solo afecta al anidar).
- La resolución del invitado se escala; no se adapta a la ventana (pedirle al invitado que cambie de resolución
  dejaba la imagen recortada en pantallas HiDPI, así que se desactivó).
- Driver de pruebas: escribir en un MakiOS anidado con automatización pierde modificadores (Mayús/Ctrl) por el doble
  VNC; con un teclado real no ocurre.
- En el live, `root` no tiene contraseña (en el instalado sí: se pide al instalar).

### Nivel 2.5 — Portátiles, red y pantalla (0.4.0)
- [x] Wi-Fi con `iwd`: lista de redes con señal y candado, conectar con contraseña (makid actúa como agente
      de iwd: sin ficheros intermedios), errores claros, olvidar red, encender/apagar; firmware Intel, Realtek,
      MediaTek, Qualcomm/Atheros y Broadcom en la ISO
- [x] Indicador de red: cable (IP) / Wi-Fi (barras de señal)
- [x] Batería: porcentaje dentro del icono, rayo al cargar, rojo por debajo del 15 %, tiempo restante en el tooltip
- [x] Resolución de la VM: noVNC pide al invitado el tamaño de la ventana (ventana y pantalla completa)
- [x] Vídeo `virtio` también para Windows (necesario para cambiar de resolución con el driver virtio-win)
- [x] La sesión gráfica aplica la resolución preferida al cambiar de monitor (`wlr-randr`)

**Verificado:** Wi-Fi real dentro de una VM MakiOS con radios simuladas (`mac80211_hwsim`) y un punto de acceso
iwd: escaneo, contraseña incorrecta → error y no se guarda, contraseña correcta → conectada, olvidar.
Batería con sysfs simulado (cargando 73 %, descargando 12 %). Escalado de pantalla corregido: la animación de
entrada usaba `transform`, que falseaba las medidas de noVNC.

**Limitación de la resolución:** la VM arranca ya a la resolución de la ventana si su pantalla está abierta
durante el arranque. Al redimensionar en caliente depende del invitado: con `virtio-gpu`, el kernel Linux va
un cambio por detrás (avisa del cambio antes de recibir el EDID nuevo); Windows necesita el driver virtio-win.
Solución completa: agente en el invitado (SPICE vdagent) → pendiente.

### Nivel 3 — Gestión de recursos (0.5.0)
- [x] Política de recursos por VM guardada en sus metadatos de libvirt (`makires`)
- [x] Perfil estático: toda la RAM siempre; núcleos dedicados opcionales (1 vCPU = 1 núcleo)
- [x] Perfil dinámico: balloon según el uso real (mín.–máx., margen 25 % + 384 MiB; se contiene si
      el anfitrión va justo de RAM); más CPU (peso 2048) para el sistema en uso
- [x] Modo rendimiento = la VM se queda con el equipo: al arrancarla se guardan en disco todas las demás
      (no se pueden encender mientras tanto), y arranca con **todos los núcleos** (topología 1 zócalo),
      **casi toda la RAM** y las **GPUs elegidas** (+ funciones hermanas); con GPU propia, teclado y ratón
      por evdev (Ctrl+Ctrl alterna). Al apagarla se restaura su configuración y las VMs guardadas
      (`performance.rs`, persistente en `performance.json`)
- [x] GPUs a elegir; si se dan todas, MakiOS queda sin GPU y la VM ocupa todas las pantallas
- [x] Pantallas: la sesión publica los monitores (`wlr-randr --json` → `/api/displays`); la VM en
      rendimiento puede ocupar una pantalla concreta o todas
- [x] Motor de recursos en makid: concilia estado deseado y real cada 3 s y al instante tras cambios
- [x] Dispositivos del equipo: PCI con grupos IOMMU y nombres (`pci.ids`), USB (`usb.ids`);
      asignación `hostdev managed='yes'` (libvirt pasa el dispositivo a vfio-pci al arrancar)
- [x] Protecciones: IOMMU obligatorio, GPU de arranque del anfitrión y dispositivos de entrada
      solo con confirmación, PCI solo con la VM apagada, funciones hermanas (audio HDMI) juntas
- [x] Sistema: `intel_iommu=on iommu=pt` en la ISO y en el instalado, módulos VFIO, servicio `cgroups`
      (verificado en MakiOS: prioridad 1024 → 8192 al activar el modo rendimiento)
- [x] Evaluación reproducible: `scripts/eval-resources.sh` → [`docs/EVALUACION.md`](EVALUACION.md)
- [ ] Varias pantallas como monitores independientes dentro de la VM (hoy «todas» = un único monitor
      que las abarca, al verse a través de MakiOS; requiere SPICE multi-head). Con GPU propia no aplica:
      cada monitor conectado a esa GPU es un monitor real de la VM
- [ ] Looking Glass (pantalla de una VM con GPU propia sin cable/monitor extra) — no empaquetado en Alpine
- [ ] Hugepages y aislamiento del anfitrión (`isolcpus`) para el modo rendimiento
- [ ] GPU passthrough en hardware real (aquí no hay IOMMU activo ni segunda GPU)

### 0.6.0 — Imágenes, memoria y correcciones de las pruebas en hardware real
- [x] Imágenes ISO desde MakiOS: catálogo (Ubuntu, Fedora, Mint, Debian, Arch, Alpine) que lee los índices
      oficiales y elige la última versión; descarga desde cualquier URL; importar desde USB (montaje solo
      lectura); borrar; progreso y cancelación. Windows: instrucciones (no hay enlace directo estable)
- [x] Con una VM en modo rendimiento, las VMs nuevas se crean apagadas
- [x] Crear VM: al cambiar de sistema se aplican sus valores recomendados salvo los tocados a mano
- [x] RAM del modo rendimiento según lo realmente libre (tras guardar las demás VMs y, con GPU, parar el
      escritorio) menos lo que necesita QEMU (~160 MiB + 1,5 %) y 256 MiB de margen; la interfaz muestra
      la misma cifra que se aplicará
- [x] Con GPU en modo rendimiento, el escritorio se para (el compositor abre todas las GPUs y bloquearía
      la de la VM) y vuelve limitado a las GPUs que conserva el anfitrión (`WLR_DRM_DEVICES`)
- [x] MakiOS más ligero: el live ya no copia el firmware a la RAM (lo lee del modloop del USB; el instalador
      añade el que necesita el equipo), WebKit con modo de bajo consumo y límite de memoria, 2 consolas
      de texto en vez de 5. Live en VM de 4 GiB: +463 MB libres (2 099 → 2 562 MB)

### 0.6.1 — Identidad visual
- [x] Logo e icono propios (cobaya): icono en la barra superior y en el menú de sistema, logo en el
      instalador y en el README
- [x] Animación de arranque: `maki-shell` la muestra en cuanto arranca la sesión gráfica, espera a
      makid sin reiniciarla y la interfaz la desvanece al tener datos (`scripts/gen-splash.py`)

### 0.6.2 — Ocultar que es una máquina virtual
- [x] `stealth.rs`: identidad SMBIOS del anfitrión (BIOS, sistema, placa, chasis) con números de serie
      propios de cada VM, ids OEM de ACPI reales (ALASKA / A M I), números de serie y modelo de los
      discos (SATA con el modelo del disco del equipo), MAC de un fabricante real, sin RNG virtio y,
      en Windows, firma de KVM oculta y vendor id de Hyper-V neutro
- [x] Opcional en cada VM («Ocultar que es una máquina virtual», próximo arranque, reversible) y siempre
      activo en modo rendimiento; verificado con libvirt 12.9 / QEMU 11.1 y desde un invitado
- [x] Modo rendimiento: firma de KVM oculta en todos los invitados y TSC invariante expuesto
      (`migratable='off'`): Linux usa el TSC como reloj sin perder rendimiento (la VM no comparte CPU);
      a cambio, esa VM no se puede guardar en disco (se bloquea con un aviso)
- [ ] Descartado por rendimiento (hablado): bit *hypervisor* de CPUID, dispositivos virtio

### 0.6.3 — Instalar en una partición y TSC opcional
- [x] Instalador: disco completo o **una partición** (UEFI). Solo se formatea esa partición; GRUB va a
      `EFI/alpine` de la partición EFI existente, se conserva `EFI/BOOT/BOOTX64.EFI`, se crea la entrada
      «MakiOS» en el firmware y Windows aparece en el menú de GRUB. Probado en VM con un arranque dual
      simulado (archivos de Windows intactos, arranca desde la partición)
- [x] Modo rendimiento: «Reloj nativo del procesador (TSC invariante)» pasa a ser opcional (desactivado
      por defecto): sin él la VM se puede guardar en disco y los Linux conservan la firma de KVM

### Nivel 4 — Escritorio avanzado
- [ ] Integración de aplicaciones invitadas (modo integrado)
- [ ] Transiciones animadas entre sesiones
- [ ] Compatibilidad ampliada de hardware

## Decisiones tomadas
- Backend en **Rust** (crate `virt` 0.5, axum 0.8): binario único, enlaza directamente con libvirt.
- `makid` escucha por defecto en `127.0.0.1:7878`; el acceso a libvirt se hace con los permisos del usuario del servicio (grupo `libvirt` o root en el servicio OpenRC).
- Desarrollo en CachyOS, validación continua en Alpine (contenedor).
