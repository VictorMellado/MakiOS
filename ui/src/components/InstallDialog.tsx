// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useRef, useState } from "react";
import { api, formatBytes, type InstallState, type SystemDisk, type SystemInfo } from "../api";

interface Props {
  system: SystemInfo;
  onClose: () => void;
}

/** Wizard that installs the running live MakiOS onto a disk. */
export function InstallDialog({ system, onClose }: Props) {
  const [disks, setDisks] = useState<SystemDisk[] | null>(null);
  const [disk, setDisk] = useState("");
  const [hostname, setHostname] = useState("makios");
  const [pw, setPw] = useState("");
  const [pw2, setPw2] = useState("");
  const [confirm, setConfirm] = useState("");
  const [state, setState] = useState<InstallState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [rebooting, setRebooting] = useState(false);
  const logRef = useRef<HTMLPreElement>(null);

  useEffect(() => {
    api.disks().then(setDisks).catch((e) => setError(String(e.message ?? e)));
    // Resume a running installation if the dialog is reopened.
    api.installState().then((st) => st.status !== "idle" && setState(st)).catch(() => undefined);
  }, []);

  const running = state?.status === "running";
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => api.installState().then(setState).catch(() => undefined), 1000);
    return () => clearInterval(t);
  }, [running]);

  useEffect(() => {
    logRef.current?.scrollTo({ top: logRef.current.scrollHeight });
  }, [state?.log]);

  const chosen = disks?.find((d) => d.path === disk);
  const hostOk = /^[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?$/.test(hostname);
  const pwOk = pw.length >= 6 && pw === pw2 && !/[:\n]/.test(pw);
  const canInstall = !!chosen && !chosen.in_use && hostOk && pwOk && confirm === disk;

  const start = async () => {
    setError(null);
    try {
      setState(await api.install({ disk, confirm, hostname, root_password: pw }));
      setPw("");
      setPw2("");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  const reboot = async () => {
    setRebooting(true);
    try {
      await api.power("reboot");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setRebooting(false);
    }
  };

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !running && onClose()}>
      <div className="modal wide">
        <img className="install-logo" src="/makios-logo.svg" alt="MakiOS" />
        <h2>Instalar MakiOS en el disco</h2>

        {!state ? (
          <>
            <p className="muted">
              Copia este sistema al disco para usarlo sin el USB/ISO y conservar tus máquinas virtuales. Arranque:{" "}
              {system.efi ? "UEFI" : "BIOS"}.
            </p>

            <div className="field">
              <span>Disco de destino</span>
              {disks === null ? (
                <p className="muted">Buscando discos…</p>
              ) : disks.length === 0 ? (
                <p className="error-text">No se ha encontrado ningún disco.</p>
              ) : (
                <div className="disk-list">
                  {disks.map((d) => (
                    <label key={d.path} className={`disk-option ${d.in_use ? "disabled" : ""} ${disk === d.path ? "selected" : ""}`}>
                      <input
                        type="radio"
                        name="disk"
                        value={d.path}
                        disabled={d.in_use}
                        checked={disk === d.path}
                        onChange={() => {
                          setDisk(d.path);
                          setConfirm("");
                        }}
                      />
                      <span className="disk-main">
                        <b>{d.path}</b> · {formatBytes(d.size_bytes)}
                        {d.removable && <span className="tag">extraíble</span>}
                      </span>
                      <span className="muted small">{d.in_use ? "En uso (medio de arranque)" : d.model || "Disco"}</span>
                    </label>
                  ))}
                </div>
              )}
            </div>

            <label className="field">
              <span>Nombre del equipo</span>
              <input value={hostname} onChange={(e) => setHostname(e.target.value)} aria-invalid={!hostOk} />
            </label>
            <div className="two">
              <label className="field">
                <span>Contraseña de root</span>
                <input type="password" autoComplete="new-password" value={pw} onChange={(e) => setPw(e.target.value)} />
              </label>
              <label className="field">
                <span>Repítela</span>
                <input
                  type="password"
                  autoComplete="new-password"
                  value={pw2}
                  onChange={(e) => setPw2(e.target.value)}
                  aria-invalid={pw2.length > 0 && pw !== pw2}
                />
              </label>
            </div>
            <small className="muted">Mínimo 6 caracteres. Se usa en las consolas de texto (Ctrl+Alt+F2).</small>

            {chosen && (
              <div className="confirm">
                <p>
                  <b>Se borrará todo el contenido de {chosen.path}</b> ({formatBytes(chosen.size_bytes)}
                  {chosen.model ? `, ${chosen.model}` : ""}). Escribe <code>{chosen.path}</code> para confirmar:
                </p>
                <input value={confirm} onChange={(e) => setConfirm(e.target.value)} placeholder={chosen.path} />
              </div>
            )}

            {error && <p className="error-text">{error}</p>}
            <div className="modal-actions">
              <button className="btn ghost" onClick={onClose}>
                Cancelar
              </button>
              <button className="btn danger" disabled={!canInstall} onClick={start}>
                Borrar el disco e instalar
              </button>
            </div>
          </>
        ) : (
          <>
            <p>
              {state.status === "running" && <>Instalando en {state.disk}… no apagues el equipo.</>}
              {state.status === "done" && (
                <b className="state state-running">MakiOS se ha instalado en {state.disk}.</b>
              )}
              {state.status === "failed" && <b className="error-text">La instalación ha fallado.</b>}
            </p>
            {running && <div className="progress-indeterminate" />}
            <pre className="install-log" ref={logRef}>
              {state.log || "…"}
            </pre>
            {state.status === "done" && (
              <p className="note">Retira el USB o la ISO de instalación antes de reiniciar para arrancar desde el disco.</p>
            )}
            {error && <p className="error-text">{error}</p>}
            <div className="modal-actions">
              {!running && (
                <button className="btn ghost" onClick={state.status === "failed" ? () => setState(null) : onClose}>
                  {state.status === "failed" ? "Volver" : "Cerrar"}
                </button>
              )}
              {state.status === "done" && system.power && (
                <button className="btn primary" onClick={reboot} disabled={rebooting}>
                  {rebooting ? "Reiniciando…" : "Reiniciar ahora"}
                </button>
              )}
            </div>
          </>
        )}
      </div>
    </div>
  );
}
