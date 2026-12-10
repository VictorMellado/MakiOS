// SPDX-License-Identifier: GPL-3.0-or-later
import { formatMib, STATE_LABEL, type DisplayMode, type EngineStatus, type HostStatus, type LeavePolicy, type Session } from "../api";
import { OsIcon } from "./OsIcon";
import { VmDetailPanel } from "./VmDetailPanel";

interface Props {
  host: HostStatus | null;
  sessions: Session[];
  engine: EngineStatus | null;
  selected: string | null;
  onSelect: (uuid: string | null) => void;
  onCreate: () => void;
  onMedia: () => void;
  onChanged: () => void;
  onOpen: (uuid: string) => void;
  onSessionPrefs: (uuid: string, prefs: { display_mode?: DisplayMode; on_leave?: LeavePolicy }) => void;
}

/** Management view: list of VMs and the detail/configuration panel. */
export function Admin({ host, sessions, engine, selected, onSelect, onCreate, onMedia, onChanged, onOpen, onSessionPrefs }: Props) {
  const current = selected && sessions.some((v) => v.uuid === selected) ? selected : (sessions[0]?.uuid ?? null);
  const runningCount = sessions.filter((v) => v.state === "running").length;

  return (
    <div className="admin">
      <aside className="sidebar">
        <div className="sidebar-head">
          <h2>Máquinas virtuales</h2>
          <span className="muted small">
            {runningCount}/{sessions.length} activas
          </span>
        </div>
        <ul className="vm-list">
          {sessions.map((vm) => (
            <li key={vm.uuid}>
              <button className={`vm-item ${vm.uuid === current ? "selected" : ""}`} onClick={() => onSelect(vm.uuid)}>
                <OsIcon os={vm.os} />
                <span className="vm-item-text">
                  <span className="vm-name">
                    {vm.resources.performance && <span title="Modo rendimiento">⚡ </span>}
                    {vm.name}
                  </span>
                  <span className="muted small">
                    {vm.vcpus} vCPU · {formatMib(vm.memory_mib)}
                  </span>
                </span>
                <span className={`dot dot-${vm.state}`} title={STATE_LABEL[vm.state]} />
              </button>
            </li>
          ))}
        </ul>
        {sessions.length === 0 && <p className="muted empty-list">Aún no hay máquinas virtuales.</p>}
        <button className="btn ghost" onClick={onMedia}>
          Imágenes ISO…
        </button>
        <button className="btn primary block" onClick={onCreate} disabled={!host}>
          + Nueva máquina virtual
        </button>
      </aside>

      {current ? (
        <VmDetailPanel
          key={current}
          uuid={current}
          host={host}
          session={sessions.find((s) => s.uuid === current) ?? null}
          engine={engine}
          onChanged={onChanged}
          onDeleted={() => {
            onSelect(null);
            onChanged();
          }}
          onOpen={onOpen}
          onSessionPrefs={onSessionPrefs}
        />
      ) : (
        <section className="detail empty">
          <div>
            <h2>Bienvenido a MakiOS</h2>
            <p className="muted">Crea tu primera máquina virtual para empezar.</p>
          </div>
        </section>
      )}
    </div>
  );
}
