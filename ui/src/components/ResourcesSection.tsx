import { useState } from "react";
import {
  api,
  formatCpus,
  formatMib,
  OTHERS_LABEL,
  type EngineStatus,
  type OthersPolicy,
  type ResourcePolicy,
  type VmDetail,
} from "../api";

interface Props {
  vm: VmDetail;
  engine: EngineStatus | null;
  onChanged: () => void;
}

/** Resource profile (static / dynamic) and performance mode of a VM. */
export function ResourcesSection({ vm, engine, onChanged }: Props) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const p = vm.resources;
  const running = vm.state === "running" || vm.state === "paused";
  const live = engine?.vms[vm.uuid];
  const isPerf = engine?.performance_vm === vm.uuid;
  const defaultMin = Math.max(256, Math.round(vm.memory_mib / 2 / 256) * 256);
  const [minMem, setMinMem] = useState(p.min_memory_mib ?? defaultMin);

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

  const liveCores = live ? formatCpus(live.vcpu_pins.flat()) : null;
  const liveMem = live?.memory_kib ? formatMib(Math.round(live.memory_kib / 1024)) : null;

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
            <small className="muted">Para usar esta VM como si fuera el sistema principal (juegos, trabajo pesado).</small>
          </span>
          <span className="switch">
            <input type="checkbox" checked={p.performance} disabled={busy} onChange={(e) => save({ performance: e.target.checked })} />
            <span />
          </span>
        </label>
        {p.performance && (
          <>
            <p className="small perf-desc">
              Mientras esté encendida tendrá núcleos exclusivos, la máxima prioridad de CPU y toda su memoria.
            </p>
            <label className="field">
              <span>Las demás máquinas virtuales…</span>
              <select value={p.others} disabled={busy} onChange={(e) => save({ others: e.target.value as OthersPolicy })}>
                {(Object.keys(OTHERS_LABEL) as OthersPolicy[]).map((o) => (
                  <option key={o} value={o}>
                    {OTHERS_LABEL[o]}
                  </option>
                ))}
              </select>
            </label>
          </>
        )}
      </div>

      {running && live && (
        <div className="live-state">
          <span className="muted small">Ahora mismo</span>
          <span>
            {isPerf && <b className="perf-badge">⚡ en modo rendimiento</b>} Núcleos del equipo: <b>{liveCores}</b>
          </span>
          <span>
            RAM asignada: <b>{liveMem ?? "—"}</b>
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
