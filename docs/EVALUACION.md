# Evaluación de los perfiles de recursos (Nivel 3)

Reproducible con `scripts/eval-resources.sh` sobre «MakiOS en contenedor».

## Montaje

- Anfitrión: 6 núcleos (sin SMT), 15,5 GiB de RAM; KVM. MakiOS corre aquí dentro de un
  contenedor sobre otra distribución, así que el escritorio y los servicios de esa
  distribución también usan CPU.
- Dos VMs Alpine (`bench-a`, `bench-b`), 4 vCPU y 512 MiB cada una.
- Medido con libvirt durante 20 s:
  - **CPU** — tiempo de CPU recibido, en núcleos equivalentes (1,00 = un núcleo entero).
  - **Espera** — suma de `vcpu.N.delay`: tiempo que sus vCPUs pasaron listas para
    ejecutarse pero sin núcleo libre (en núcleos equivalentes).

## Resultados (2026-12-08)

| Configuración | bench-a vCPU | bench-a CPU | bench-a espera | bench-b CPU | bench-b espera |
|---|---|---|---|---|---|
| Compartiendo el equipo (4 bucles en cada VM) | 4 | 2,78 | 1,26 | 2,79 | 1,24 |
| bench-a en modo rendimiento (un bucle por núcleo) | 6 | **5,40** | 0,65 | 0 (guardada) | 0 |

- Compartiendo el equipo, cada VM consigue algo menos de 3 núcleos y sus vCPUs pasan
  más de un núcleo entero esperando.
- En **modo rendimiento**, `bench-b` se guarda en disco sola y `bench-a` arranca con
  **6 vCPU** (uno por núcleo, topología de 1 zócalo × 6 núcleos), fijadas 1:1, y casi
  toda la RAM libre (9 GiB aquí): recibe **5,40 núcleos (+94 %)**, el 90 % del equipo.
- El 10 % restante y la espera residual son los procesos del propio anfitrión (aquí, el
  escritorio y Docker de la distribución que aloja el contenedor). En MakiOS instalado
  el anfitrión es mínimo (makid + compositor), así que la VM se acerca más al 100 %.

Versión anterior del modo rendimiento (0.5.0, solo afinidad + pausa, sin reconfigurar
la VM): 4 núcleos exclusivos → 3,69 de CPU (otras con menos prioridad) o 4,00 (otras
en pausa). El modo actual da a la VM **todos** los núcleos, no solo los que tenía.

**Verificado en MakiOS 0.5.0** (live, dentro de una VM con KVM anidado): el servicio `cgroups`
deja activos los controladores `cpuset cpu io memory…`; una VM recién creada tiene
`cpu_shares` 1024 y, al activar su modo rendimiento, el motor la sube a **8192** y fija sus
vCPUs en los núcleos exclusivos (1 y 2); `/api/resources` informa `cpu_weights: true`.

## Memoria (perfil dinámico)

VM Alpine de 768 MiB con perfil dinámico (mínimo 512 MiB): usa ~150 MiB, así que el
balloon baja a **≈574 MiB** (uso × 1,25 + 384 MiB de margen) y devuelve ~190 MiB al
anfitrión; si otra VM entra en modo rendimiento, baja al mínimo (512 MiB). Con perfil
estático la VM conserva siempre sus 768 MiB.

## Cómo funciona cada perfil

| | Estático | Dinámico | Modo rendimiento |
|---|---|---|---|
| Núcleos | Los configurados; compartidos o **dedicados** (opción) | Los configurados, compartidos | **Todos** los del equipo (1 vCPU por núcleo, fijadas 1:1) |
| RAM | La configurada, siempre | Sigue el uso real, entre mínimo y máximo | **Casi toda** (el anfitrión se queda max(1,5 GiB, 10 %)) |
| GPU | — | — | Las elegidas (VFIO); si son todas, MakiOS se queda sin pantalla |
| Prioridad CPU | Normal (1024) | Normal; **2048** si es el sistema en uso | 8192 |
| Otras VMs | — | — | **Se guardan en disco** y vuelven al apagarla; no se pueden encender mientras tanto |
| Teclado/ratón | — | — | Con GPU propia pasan a la VM (evdev); **Ctrl izq. + Ctrl der.** los alterna |
