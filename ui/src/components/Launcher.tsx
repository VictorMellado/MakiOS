// SPDX-License-Identifier: GPL-3.0-or-later
import { formatMib, MODE_LABEL, OS_LABEL, STATE_LABEL, type Session } from "../api";
import { OsIcon } from "./OsIcon";

interface Props {
  sessions: Session[];
  pending: string | null;
  onActivate: (uuid: string) => void;
  onManage: (uuid: string) => void;
  onCreate: () => void;
}

/** Operating-system selector: the MakiOS home screen. */
export function Launcher({ sessions, pending, onActivate, onManage, onCreate }: Props) {
  return (
    <div className="launcher">
      <div className="launcher-head">
        <h1>¿Qué sistema quieres usar?</h1>
        <p className="muted">
          Cambia de sistema en cualquier momento con <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Espacio</kbd>, o con{" "}
          <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>1…9</kbd>. Vuelve aquí con <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>0</kbd>.
        </p>
      </div>
      <div className="tiles">
        {sessions.map((s, i) => {
          const busy = pending === s.uuid;
          return (
            <div key={s.uuid} className={`tile state-${s.state}`}>
              <button className="tile-main" onClick={() => onActivate(s.uuid)} disabled={busy}>
                {i < 9 && <span className="tile-key">{i + 1}</span>}
                <OsIcon os={s.os} size={64} />
                <span className="tile-name">
                  {s.resources.performance && (
                    <span className="perf-mark" title="Modo rendimiento">
                      ⚡
                    </span>
                  )}
                  {s.name}
                </span>
                <span className="tile-meta muted">
                  {OS_LABEL[s.os]} · {s.vcpus} vCPU · {formatMib(s.memory_mib)}
                </span>
                <span className="tile-state">
                  <span className={`dot dot-${s.state}`} />
                  {busy ? "Abriendo…" : s.saved && s.state === "shutoff" ? "Guardada en disco" : STATE_LABEL[s.state]}
                </span>
              </button>
              <div className="tile-foot">
                <span className="muted small">
                  {MODE_LABEL[s.display_mode]} · {s.resources.profile === "static" ? "estático" : "dinámico"}
                </span>
                <button className="link" onClick={() => onManage(s.uuid)}>
                  Configurar
                </button>
              </div>
            </div>
          );
        })}
        <button className="tile tile-new" onClick={onCreate}>
          <span className="plus">+</span>
          <span>Nueva máquina virtual</span>
        </button>
      </div>
    </div>
  );
}
