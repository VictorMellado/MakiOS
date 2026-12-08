# Evaluación de los perfiles de recursos (Nivel 3)

Reproducible con `scripts/eval-resources.sh` sobre «MakiOS en contenedor».

## Montaje

- Anfitrión: 6 núcleos (sin SMT), 15,5 GiB de RAM; KVM.
- Dos VMs Alpine (`bench-a`, `bench-b`), 4 vCPU y 512 MiB cada una, con 4 bucles de CPU
  en cada una: **8 hilos que quieren CPU para 6 núcleos** (contención real).
- Medido con libvirt durante 20 s:
  - **CPU** — tiempo de CPU recibido, en núcleos equivalentes (1,00 = un núcleo entero).
  - **Espera** — suma de `vcpu.N.delay`: tiempo que sus vCPUs pasaron listas para
    ejecutarse pero sin núcleo libre (en núcleos equivalentes).

## Resultados (2026-12-08)

| Configuración | bench-a CPU | bench-a espera | bench-b CPU | bench-b espera |
|---|---|---|---|---|
| Sin modo rendimiento | 2,93 | 1,11 | 2,76 | 1,28 |
| bench-a en rendimiento · otras con menos prioridad | 3,69 | 0,34 | 2,01 | 2,03 |
| bench-a en rendimiento · otras en pausa | 4,00 | 0,01 | 0,00 | 0,00 |

- **Modo rendimiento («menos prioridad»)**: `bench-a` recibe un **26 % más de CPU** y su
  espera cae un **69 %**. Tiene los núcleos 1-4 en exclusiva respecto a otras VMs;
  `bench-b` queda confinada en los núcleos 0 y 5 (≈2 núcleos).
- **Modo rendimiento («pausar»)**: `bench-a` obtiene sus 4 núcleos completos y su espera
  es prácticamente nula.
- La espera residual de `bench-a` en el segundo caso se debe a los procesos del propio
  anfitrión (escritorio, Docker…), que también pueden usar esos núcleos: el modo
  rendimiento aparta a las **otras VMs**, no al sistema anfitrión. Aislar también el
  anfitrión requeriría reservar núcleos en el arranque (`isolcpus`/cgroups cpuset).

En este entorno de pruebas (contenedor) no hay controlador de CPU de cgroups, así que
los números anteriores se deben **solo a la afinidad de núcleos y a la pausa**. En
MakiOS real (servicio `cgroups` de OpenRC) se suman los pesos de CPU (prioridad 8192
para la VM en rendimiento frente a 128 para el resto), que actúan en los núcleos
compartidos.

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

| | Estático | Dinámico | Modo rendimiento (se suma al perfil) |
|---|---|---|---|
| RAM | Toda, siempre | Sigue el uso real, entre mínimo y máximo | Toda; las dinámicas bajan a su mínimo |
| Núcleos | Compartidos, o **dedicados** (opción) | Compartidos | **Exclusivos** (1 por vCPU); el anfitrión se queda el núcleo 0 |
| Prioridad CPU | Normal (1024) | Normal; **2048** si es el sistema en uso | **8192**; las demás 128 |
| Otras VMs | — | — | Menos prioridad, pausa o guardado en disco (se restauran al salir) |
