// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useState } from "react";
import {
  api,
  formatMib,
  LEAVE_LABEL,
  MODE_LABEL,
  OS_LABEL,
  STATE_LABEL,
  type DisplayMode,
  type EngineStatus,
  type HostStatus,
  type LeavePolicy,
  type Media,
  type Session,
  type VmAction,
} from "../api";
import { usePoll } from "../hooks";
import { DevicesSection } from "./DevicesSection";
import { OsIcon } from "./OsIcon";
import { ResourcesSection } from "./ResourcesSection";

interface Props {
  uuid: string;
  host: HostStatus | null;
  session: Session | null;
  engine: EngineStatus | null;
  onChanged: () => void;
  onDeleted: () => void;
  onOpen: (uuid: string) => void;
  onSessionPrefs: (uuid: string, prefs: { display_mode?: DisplayMode; on_leave?: LeavePolicy }) => void;
}

/** Panel de detalle y control de una VM. */
export function VmDetailPanel({ uuid, host, session, engine, onChanged, onDeleted, onOpen, onSessionPrefs }: Props) {
  const { data: vm, error, refresh } = usePoll(() => api.vm(uuid), 2000, [uuid]);
  const [busy, setBusy] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [vcpus, setVcpus] = useState(0);
  const [memory, setMemory] = useState(0);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [removeDisks, setRemoveDisks] = useState(true);
  const [media, setMedia] = useState<Media[]>([]);
  const [inserting, setInserting] = useState(false);

  // Sincroniza el editor de recursos al cambiar de VM o tras guardar.
  useEffect(() => {
    if (vm) {
      setVcpus(vm.vcpus);
      setMemory(vm.memory_mib);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [vm?.uuid, vm?.vcpus, vm?.memory_mib]);

  useEffect(() => {
    if (inserting) api.media().then(setMedia).catch(() => setMedia([]));
  }, [inserting]);

  useEffect(() => {
    setConfirmDelete(false);
    setActionError(null);
  }, [uuid]);

  if (!vm) return <section className="detail empty">{error ?? "Cargando…"}</section>;

  const run = async (label: string, fn: () => Promise<unknown>) => {
    setBusy(label);
    setActionError(null);
    try {
      await fn();
      await refresh();
      onChanged();
    } catch (e) {
      setActionError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };
  const act = (a: VmAction) => run(a, () => api.action(vm.uuid, a));

  const running = vm.state === "running";
  const paused = vm.state === "paused";
  const off = vm.state === "shutoff" || vm.state === "crashed";
  const dirty = vcpus !== vm.vcpus || memory !== vm.memory_mib;
  const hostCpus = host?.cpus ?? 64;
  const hostMemMib = Math.floor((host?.memory_total_kib ?? 0) / 1024) || 65536;

  return (
    <section className="detail">
      <header className="detail-head">
        <OsIcon os={vm.os} size={44} />
        <div>
          <h2>{vm.name}</h2>
          <div className="muted">
            {OS_LABEL[vm.os]} · <span className={`state state-${vm.state}`}>{STATE_LABEL[vm.state]}</span>
          </div>
        </div>
        <div className="spacer" />
        <button className="btn primary" onClick={() => onOpen(vm.uuid)}>
          {running || paused ? "Ir a este sistema" : vm.saved ? "Restaurar y abrir" : "Iniciar y abrir"}
        </button>
      </header>

      <div className="actions">
        {off && (
          <button className="btn" disabled={!!busy} onClick={() => act("start")}>
            {vm.saved ? "Restaurar en segundo plano" : "Iniciar en segundo plano"}
          </button>
        )}
        {running && (
          <>
            <button className="btn" disabled={!!busy} onClick={() => act("shutdown")}>
              Apagar
            </button>
            <button className="btn" disabled={!!busy} onClick={() => act("reboot")}>
              Reiniciar
            </button>
            <button className="btn" disabled={!!busy} onClick={() => act("pause")}>
              Pausar
            </button>
            <button className="btn" disabled={!!busy} onClick={() => act("save")} title="Guarda la memoria en disco y libera CPU y RAM">
              Suspender a disco
            </button>
          </>
        )}
        {paused && (
          <button className="btn primary" disabled={!!busy} onClick={() => act("resume")}>
            Reanudar
          </button>
        )}
        {!off && (
          <button className="btn danger" disabled={!!busy} onClick={() => act("destroy")} title="Equivale a desenchufar el equipo">
            Forzar apagado
          </button>
        )}
      </div>
      {vm.saved && off && <p className="note">Tiene un estado guardado en disco: al iniciarla continuará donde se quedó.</p>}
      {busy && <p className="muted">Ejecutando «{busy}»…</p>}
      {actionError && <p className="error-text">{actionError}</p>}

      <div className="cards">
        <div className="card">
          <h3>CPU</h3>
          <div className="big">{vm.vcpus} vCPU</div>
          <Meter value={running ? vm.cpu_usage : 0} label={running ? `${vm.cpu_usage.toFixed(0)} % de uso` : "—"} />
        </div>
        <div className="card">
          <h3>Memoria</h3>
          <div className="big">{formatMib(vm.memory_mib)}</div>
          <Meter
            value={vm.memory_mib ? (vm.current_memory_mib * 100) / vm.memory_mib : 0}
            label={vm.current_memory_mib ? `${formatMib(vm.current_memory_mib)} asignados` : "—"}
            warnHigh={false}
          />
        </div>
      </div>

      {session && (
        <>
          <h3 className="section-title">Sesión</h3>
          <div className="resources">
            <div className="field">
              <span>Modo de visualización</span>
              <div className="segmented">
                {(["window", "fullscreen"] as DisplayMode[]).map((m) => (
                  <button
                    type="button"
                    key={m}
                    className={session.display_mode === m ? "active" : ""}
                    onClick={() => onSessionPrefs(vm.uuid, { display_mode: m })}
                  >
                    {MODE_LABEL[m]}
                  </button>
                ))}
              </div>
            </div>
            <label className="field">
              <span>Al cambiar a otro sistema</span>
              <select
                value={session.on_leave}
                onChange={(e) => onSessionPrefs(vm.uuid, { on_leave: e.target.value as LeavePolicy })}
              >
                {(Object.keys(LEAVE_LABEL) as LeavePolicy[]).map((p) => (
                  <option key={p} value={p}>
                    {LEAVE_LABEL[p]}
                  </option>
                ))}
              </select>
            </label>
          </div>
        </>
      )}

      <h3 className="section-title">Perfil y rendimiento</h3>
      <ResourcesSection
        vm={vm}
        host={host}
        engine={engine}
        onChanged={() => {
          refresh();
          onChanged();
        }}
      />

      <h3 className="section-title">CPU y memoria</h3>
      <div className="resources">
        <label className="field">
          <span>
            vCPU <b>{vcpus}</b>
          </span>
          <input type="range" min={1} max={hostCpus} value={vcpus} disabled={!off} onChange={(e) => setVcpus(+e.target.value)} />
        </label>
        <label className="field">
          <span>
            Memoria <b>{formatMib(memory)}</b>
          </span>
          <input
            type="range"
            min={256}
            max={hostMemMib}
            step={256}
            value={memory}
            disabled={!off}
            onChange={(e) => setMemory(+e.target.value)}
          />
        </label>
        {!off && <p className="muted">Apaga la VM para cambiar sus recursos.</p>}
        {off && dirty && (
          <button
            className="btn primary"
            disabled={!!busy}
            onClick={() => run("guardar", () => api.update(vm.uuid, { vcpus, memory_mib: memory }))}
          >
            Guardar recursos
          </button>
        )}
      </div>

      <h3 className="section-title">Almacenamiento</h3>
      <ul className="disks">
        {vm.disks.map((d) => (
          <li key={d.target}>
            <span className="tag">{d.device === "cdrom" ? "CD/DVD" : "Disco"}</span>
            <code>{d.target}</code>
            <span className="muted path">{d.source ?? "vacío"}</span>
            {d.device === "cdrom" && (
              <span className="disk-actions">
                {d.source && (
                  <button className="link" disabled={!!busy} onClick={() => run("expulsar", () => api.setMedia(vm.uuid, null))}>
                    Expulsar
                  </button>
                )}
                {inserting ? (
                  <select
                    autoFocus
                    defaultValue=""
                    onChange={(e) => {
                      setInserting(false);
                      if (e.target.value) run("insertar", () => api.setMedia(vm.uuid, e.target.value));
                    }}
                    onBlur={() => setInserting(false)}
                  >
                    <option value="">Elige una ISO…</option>
                    {media.map((m) => (
                      <option key={m.path} value={m.path}>
                        {m.name}
                      </option>
                    ))}
                  </select>
                ) : (
                  <button className="link" disabled={!!busy} onClick={() => setInserting(true)}>
                    {d.source ? "Cambiar" : "Insertar ISO"}
                  </button>
                )}
              </span>
            )}
          </li>
        ))}
      </ul>

      <h3 className="section-title">Dispositivos del equipo</h3>
      <DevicesSection
        vm={vm}
        onChanged={() => {
          refresh();
          onChanged();
        }}
      />

      <h3 className="section-title">Zona peligrosa</h3>
      {!confirmDelete ? (
        <button className="btn danger ghost" onClick={() => setConfirmDelete(true)}>
          Eliminar máquina virtual…
        </button>
      ) : (
        <div className="confirm">
          <p>
            ¿Eliminar <b>{vm.name}</b>? {!off && "Se forzará su apagado. "}Esta acción no se puede deshacer.
          </p>
          <label className="check">
            <input type="checkbox" checked={removeDisks} onChange={(e) => setRemoveDisks(e.target.checked)} />
            Borrar también sus discos virtuales
          </label>
          <div className="modal-actions">
            <button className="btn ghost" onClick={() => setConfirmDelete(false)}>
              Cancelar
            </button>
            <button
              className="btn danger"
              disabled={!!busy}
              onClick={async () => {
                setBusy("eliminar");
                try {
                  await api.remove(vm.uuid, removeDisks);
                  onDeleted();
                } catch (e) {
                  setActionError(e instanceof Error ? e.message : String(e));
                  setBusy(null);
                }
              }}
            >
              Eliminar
            </button>
          </div>
        </div>
      )}

      <p className="uuid muted">UUID {vm.uuid}</p>
    </section>
  );
}

export function Meter({ value, label, warnHigh = true }: { value: number; label: string; warnHigh?: boolean }) {
  const v = Math.max(0, Math.min(100, value));
  return (
    <div className="meter" role="meter" aria-valuenow={Math.round(v)} aria-valuemin={0} aria-valuemax={100}>
      <div className="meter-track">
        <div className={`meter-fill ${warnHigh && v > 85 ? "hot" : ""}`} style={{ width: `${v}%` }} />
      </div>
      <span className="muted">{label}</span>
    </div>
  );
}
