// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useState } from "react";
import {
  api,
  formatCpus,
  formatMib,
  type Display,
  type EngineStatus,
  type HostDevices,
  type HostStatus,
  type ResourcePolicy,
  type VmDetail,
} from "../api";

interface Props {
  vm: VmDetail;
  host: HostStatus | null;
  engine: EngineStatus | null;
  onChanged: () => void;
}

/** Resource profile (static / dynamic) and performance mode of a VM. */
export function ResourcesSection({ vm, host, engine, onChanged }: Props) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [devices, setDevices] = useState<HostDevices | null>(null);
  const [displays, setDisplays] = useState<Display[]>([]);
  const p = vm.resources;
  const running = vm.state === "running" || vm.state === "paused";
  const live = engine?.vms[vm.uuid];
  const perf = engine?.performance?.uuid === vm.uuid ? engine.performance : null;
  const defaultMin = Math.max(256, Math.round(vm.memory_mib / 2 / 256) * 256);
  const [minMem, setMinMem] = useState(p.min_memory_mib ?? defaultMin);

  useEffect(() => {
    if (!p.performance) return;
    api.hostDevices().then(setDevices).catch(() => setDevices(null));
    api.displays().then(setDisplays).catch(() => setDisplays([]));
  }, [p.performance]);

  const save = async (next: Partial<ResourcePolicy>) => {
    setBusy(true);
    setError(null);
    try {
      await api.setPolicy(vm.uuid, { ...p, ...next });
      onChanged();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const gpus = devices?.pci.filter((d) => d.kind === "gpu") ?? [];
  const chosen = new Set(p.perf_gpus);
  const allGpusToVm = gpus.length > 0 && gpus.every((g) => chosen.has(g.address));
  const hostCpus = engine?.host_cpus.length ?? host?.cpus ?? 0;
  // Same figure makid will apply: free RAM once the other VMs are saved,
  // minus what QEMU needs and a small margin.
  const perfMemMib = Math.max(vm.memory_mib, engine?.perf_memory_estimate_mib ?? 0);
  const toggleGpu = (addr: string, on: boolean) =>
    save({ perf_gpus: on ? [...p.perf_gpus, addr] : p.perf_gpus.filter((g) => g !== addr) });

  return (
    <div className="resources-l3">
      <div className="field">
        <span>Perfil de recursos</span>
        <div className="segmented">
          <button type="button" className={p.profile === "static" ? "active" : ""} disabled={busy} onClick={() => save({ profile: "static" })}>
            Estático
          </button>
          <button type="button" className={p.profile === "dynamic" ? "active" : ""} disabled={busy} onClick={() => save({ profile: "dynamic" })}>
            Dinámico
          </button>
        </div>
        <small className="muted">
          {p.profile === "static"
            ? "La VM conserva siempre la CPU y la RAM configuradas, pase lo que pase en el resto del equipo."
            : "La RAM se ajusta a lo que la VM usa de verdad (entre un mínimo y su máximo) y el sistema que estás usando recibe más CPU."}
        </small>
      </div>

      {p.profile === "static" ? (
        <label className="check">
          <input type="checkbox" checked={p.dedicated_cpus} disabled={busy} onChange={(e) => save({ dedicated_cpus: e.target.checked })} />
          Núcleos dedicados (cada vCPU en su propio núcleo del equipo)
        </label>
      ) : (
        <label className="field">
          <span>
            Memoria mínima <b>{formatMib(minMem)}</b> <small className="muted">· máximo {formatMib(vm.memory_mib)}</small>
          </span>
          <input
            type="range"
            min={256}
            max={vm.memory_mib}
            step={256}
            value={Math.min(minMem, vm.memory_mib)}
            disabled={busy}
            onChange={(e) => setMinMem(+e.target.value)}
            onPointerUp={() => minMem !== p.min_memory_mib && save({ min_memory_mib: minMem })}
            onKeyUp={() => minMem !== p.min_memory_mib && save({ min_memory_mib: minMem })}
          />
          <small className="muted">Necesita el controlador «balloon» en el invitado (Linux lo trae; Windows con virtio-win).</small>
        </label>
      )}

      <div className={`perf-card ${p.performance ? "on" : ""}`}>
        <label className="perf-head">
          <span className="perf-bolt" aria-hidden>
            ⚡
          </span>
          <span>
            <b>Modo rendimiento</b>
            <small className="muted">Lo más parecido a tener el sistema instalado directamente en el equipo.</small>
          </span>
          <span className="switch">
            <input type="checkbox" checked={p.performance} disabled={busy} onChange={(e) => save({ performance: e.target.checked })} />
            <span />
          </span>
        </label>

        {p.performance && (
          <>
            <p className="small perf-desc">
              Al encenderla se queda con el equipo entero: <b>{hostCpus || "todos los"} núcleos</b>,{" "}
              <b>{engine ? `≈${formatMib(perfMemMib)} de RAM` : "casi toda la RAM"}</b> y las tarjetas gráficas que elijas.{" "}
              <b>Las demás máquinas virtuales se guardan en disco</b> y vuelven tal cual cuando la apagues.
            </p>

            <div className="field">
              <span>Tarjetas gráficas para la VM</span>
              {!devices ? (
                <small className="muted">Buscando tarjetas gráficas…</small>
              ) : gpus.length === 0 ? (
                <small className="muted">No se ha encontrado ninguna tarjeta gráfica.</small>
              ) : (
                <>
                  {!devices.iommu && (
                    <p className="note">
                      El IOMMU está desactivado en este equipo: la VM no puede tener GPU propia (actívalo en la BIOS/UEFI: Intel
                      VT-d o AMD-Vi). Sin GPU propia, la VM se ve a través de MakiOS.
                    </p>
                  )}
                  <ul className="gpu-choices">
                    {gpus.map((g) => (
                      <li key={g.address}>
                        <label className="check">
                          <input
                            type="checkbox"
                            checked={chosen.has(g.address)}
                            disabled={busy || !devices.iommu || (!!g.assigned_to && g.assigned_to !== vm.name)}
                            onChange={(e) => toggleGpu(g.address, e.target.checked)}
                          />
                          <span>
                            {g.name ?? `${g.vendor_id}:${g.device_id}`} <small className="muted">· {g.address}</small>
                          </span>
                          {g.boot_vga && <span className="badge warn">pantalla de MakiOS</span>}
                          {g.assigned_to && g.assigned_to !== vm.name && <span className="muted small">en «{g.assigned_to}»</span>}
                        </label>
                      </li>
                    ))}
                  </ul>
                </>
              )}
              {allGpusToVm && (
                <p className="note">
                  MakiOS se quedará sin tarjeta gráfica: mientras la VM esté encendida ocupará <b>todas las pantallas</b>. Para
                  volver a MakiOS, apaga la VM.
                </p>
              )}
              {p.perf_gpus.length > 0 && (
                <small className="muted">
                  El teclado y el ratón pasarán a la VM. Pulsa <kbd>Ctrl</kbd> izquierdo + <kbd>Ctrl</kbd> derecho para alternarlos entre la VM y
                  MakiOS.
                </small>
              )}
            </div>

            <label className="field">
              <span>Pantallas</span>
              <select
                value={allGpusToVm ? "" : (p.perf_screen ?? "")}
                disabled={busy || allGpusToVm || displays.length < 2}
                onChange={(e) => save({ perf_screen: e.target.value || null })}
              >
                <option value="">Todas las pantallas</option>
                {displays.map((d) => (
                  <option key={d.name} value={d.name}>
                    Solo {d.name}
                    {d.description ? ` (${d.description})` : ""} · {d.width}×{d.height}
                  </option>
                ))}
              </select>
              <small className="muted">
                {allGpusToVm
                  ? "Sin GPU para MakiOS, la VM usa todas las pantallas."
                  : p.perf_gpus.length > 0
                    ? "Se aplica cuando la VM se ve a través de MakiOS; las pantallas conectadas a su GPU las controla la VM."
                    : displays.length < 2
                      ? "Solo hay una pantalla conectada."
                      : "La VM se mostrará a pantalla completa en las pantallas elegidas."}
              </small>
            </label>

            <label className="check hide-vm">
              <input
                type="checkbox"
                checked={p.perf_native_tsc}
                disabled={busy || !!perf}
                onChange={(e) => save({ perf_native_tsc: e.target.checked })}
              />
              <span>
                Reloj nativo del procesador (TSC invariante)
                <small className="muted">
                  Oculta también la virtualización en Linux y da a los juegos un reloj más preciso, pero la VM no
                  se podrá guardar en disco mientras esté en modo rendimiento (solo apagar o dejarla en marcha).
                </small>
              </span>
            </label>
          </>
        )}
      </div>

      <label className="check hide-vm">
        <input
          type="checkbox"
          checked={p.hide_vm || p.performance}
          disabled={busy || p.performance || !!perf}
          onChange={(e) => save({ hide_vm: e.target.checked })}
        />
        <span>
          Ocultar que es una máquina virtual
          <small className="muted">
            {p.performance
              ? "Siempre activo en modo rendimiento."
              : "Para aplicaciones y juegos que no funcionan en VMs: la VM se presenta como un PC físico (BIOS, placa, discos y red del equipo). No reduce el rendimiento."}
            {!p.performance && running && " Se aplica en el próximo arranque."}
          </small>
        </span>
      </label>

      {perf && (
        <div className="live-state perf-live">
          <b>⚡ En modo rendimiento</b>
          <span>
            {perf.vcpus} vCPU · {formatMib(perf.memory_mib)} de RAM
            {perf.gpus.length > 0 && ` · GPU ${perf.gpus.join(", ")}`}
          </span>
          {perf.displaced.length > 0 && (
            <span className="muted small">
              {perf.displaced.length} máquina(s) virtual(es) guardada(s) en disco; se restaurarán al apagarla.
            </span>
          )}
        </div>
      )}
      {p.performance && running && !perf && (
        <p className="note">Apaga la VM y vuelve a encenderla para que arranque en modo rendimiento.</p>
      )}

      {running && live && !perf && (
        <div className="live-state">
          <span className="muted small">Ahora mismo</span>
          <span>
            Núcleos del equipo: <b>{formatCpus(live.vcpu_pins.flat())}</b>
          </span>
          <span>
            RAM asignada: <b>{live.memory_kib ? formatMib(Math.round(live.memory_kib / 1024)) : "—"}</b>
            {engine?.cpu_weights === false ? (
              <span className="muted"> · prioridades de CPU no disponibles en este equipo</span>
            ) : (
              <>
                {" "}
                · prioridad de CPU <b>{live.shares}</b>
              </>
            )}
          </span>
        </div>
      )}
      {error && <p className="error-text">{error}</p>}
    </div>
  );
}
