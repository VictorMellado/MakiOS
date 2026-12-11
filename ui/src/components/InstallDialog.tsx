// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useRef, useState } from "react";
import { api, formatBytes, type InstallState, type SystemDisk, type SystemInfo, type SystemPartition } from "../api";

interface Props {
  system: SystemInfo;
  onClose: () => void;
}

const MIN_BYTES = 8 * 1024 ** 3;

/** Why a partition cannot receive MakiOS, or null if it can. */
function partitionProblem(d: SystemDisk, p: SystemPartition): string | null {
  if (d.in_use) return "disco en uso";
  if (p.esp) return "partición EFI (arranque)";
  if (p.mounted) return "montada";
  if (p.size_bytes < MIN_BYTES) return "menos de 8 GiB";
  if (!d.partitions.some((x) => x.esp)) return "el disco no tiene partición EFI";
  return null;
}

/** Wizard that installs the running live MakiOS onto a disk or a partition. */
export function InstallDialog({ system, onClose }: Props) {
  const [disks, setDisks] = useState<SystemDisk[] | null>(null);
  const [mode, setMode] = useState<"disk" | "partition">("disk");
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
    api
      .disks()
      .then(setDisks)
      .catch((e) => setError(String(e.message ?? e)));
    // Resume a running installation if the dialog is reopened.
    api
      .installState()
      .then((st) => st.status !== "idle" && setState(st))
      .catch(() => undefined);
  }, []);

  const running = state?.status === "running";
  useEffect(() => {
    if (!running) return;
    const t = setInterval(
      () =>
        api
          .installState()
          .then(setState)
          .catch(() => undefined),
      1000,
    );
    return () => clearInterval(t);
  }, [running]);

  useEffect(() => {
    logRef.current?.scrollTo({ top: logRef.current.scrollHeight });
  }, [state?.log]);

  const chosen = mode === "disk" ? disks?.find((d) => d.path === disk) : undefined;
  const chosenPart =
    mode === "partition"
      ? disks?.flatMap((d) => d.partitions.map((p) => ({ d, p }))).find((x) => x.p.path === disk)
      : undefined;
  const hostOk = /^[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?$/.test(hostname);
  const pwOk = pw.length >= 6 && pw === pw2 && !/[:\n]/.test(pw);
  const targetOk = chosen ? !chosen.in_use : !!chosenPart && !partitionProblem(chosenPart.d, chosenPart.p);
  const canInstall = targetOk && hostOk && pwOk && confirm === disk;
  const pick = (path: string) => {
    setDisk(path);
    setConfirm("");
  };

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
        <h2>Instalar MakiOS</h2>

        {!state ? (
          <>
            <p className="muted">
              Copia este sistema al disco para usarlo sin el USB/ISO y conservar tus máquinas virtuales. Arranque:{" "}
              {system.efi ? "UEFI" : "BIOS"}.
            </p>

            <div className="segmented">
              <button
                type="button"
                className={mode === "disk" ? "active" : ""}
                onClick={() => (setMode("disk"), pick(""))}
              >
                Disco completo
              </button>
              <button
                type="button"
                className={mode === "partition" ? "active" : ""}
                disabled={!system.efi}
                title={system.efi ? undefined : "Solo arrancando en modo UEFI"}
                onClick={() => (setMode("partition"), pick(""))}
              >
                Una partición
              </button>
            </div>
            {!system.efi && (
              <small className="muted">
                Instalar en una partición solo es posible arrancando en modo UEFI (en BIOS habría que reescribir el
                arranque del disco y los demás sistemas dejarían de arrancar).
              </small>
            )}

            {mode === "partition" && (
              <div className="field">
                <span>Partición de destino</span>
                <small className="muted">
                  Solo se borra la partición elegida. El arranque se instala en la partición EFI del mismo disco sin
                  tocar los demás sistemas, y si hay un Windows aparecerá en el menú de arranque. Para hacer sitio,
                  reduce antes una partición (por ejemplo con «Administración de discos» de Windows) y crea una nueva.
                </small>
                {disks === null ? (
                  <p className="muted">Buscando particiones…</p>
                ) : (
                  <div className="disk-list">
                    {disks
                      .filter((d) => d.partitions.length > 0)
                      .map((d) => (
                        <div key={d.path} className="part-group">
                          <span className="muted small">
                            {d.path} · {d.model || "Disco"} · {formatBytes(d.size_bytes)}
                          </span>
                          {d.partitions.map((p) => {
                            const problem = partitionProblem(d, p);
                            return (
                              <label
                                key={p.path}
                                className={`disk-option ${problem ? "disabled" : ""} ${disk === p.path ? "selected" : ""}`}
                              >
                                <input
                                  type="radio"
                                  name="disk"
                                  value={p.path}
                                  disabled={!!problem}
                                  checked={disk === p.path}
                                  onChange={() => pick(p.path)}
                                />
                                <span className="disk-main">
                                  <b>{p.path}</b> · {formatBytes(p.size_bytes)}
                                  {p.fs_type && <span className="tag">{p.fs_type}</span>}
                                  {p.label && <span className="muted"> «{p.label}»</span>}
                                </span>
                                <span className="muted small">
                                  {problem ?? (p.fs_type ? "Se borrará su contenido" : "Sin formato")}
                                </span>
                              </label>
                            );
                          })}
                        </div>
                      ))}
                    {disks.every((d) => d.partitions.length === 0) && <p className="muted">No hay particiones.</p>}
                  </div>
                )}
              </div>
            )}

            {mode === "disk" && (
              <div className="field">
                <span>Disco de destino</span>
                {disks === null ? (
                  <p className="muted">Buscando discos…</p>
                ) : disks.length === 0 ? (
                  <p className="error-text">No se ha encontrado ningún disco.</p>
                ) : (
                  <div className="disk-list">
                    {disks.map((d) => (
                      <label
                        key={d.path}
                        className={`disk-option ${d.in_use ? "disabled" : ""} ${disk === d.path ? "selected" : ""}`}
                      >
                        <input
                          type="radio"
                          name="disk"
                          value={d.path}
                          disabled={d.in_use}
                          checked={disk === d.path}
                          onChange={() => pick(d.path)}
                        />
                        <span className="disk-main">
                          <b>{d.path}</b> · {formatBytes(d.size_bytes)}
                          {d.removable && <span className="tag">extraíble</span>}
                        </span>
                        <span className="muted small">
                          {d.in_use ? "En uso (medio de arranque)" : d.model || "Disco"}
                        </span>
                      </label>
                    ))}
                  </div>
                )}
              </div>
            )}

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

            {chosenPart && (
              <div className="confirm">
                <p>
                  <b>Se borrará todo el contenido de la partición {chosenPart.p.path}</b> (
                  {formatBytes(chosenPart.p.size_bytes)}
                  {chosenPart.p.fs_type ? `, ${chosenPart.p.fs_type}` : ""}
                  {chosenPart.p.label ? ` «${chosenPart.p.label}»` : ""}). El resto del disco no se toca. Escribe{" "}
                  <code>{chosenPart.p.path}</code> para confirmar:
                </p>
                <input value={confirm} onChange={(e) => setConfirm(e.target.value)} placeholder={chosenPart.p.path} />
              </div>
            )}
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
                {mode === "partition" ? "Borrar la partición e instalar" : "Borrar el disco e instalar"}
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
              <p className="note">
                Retira el USB o la ISO de instalación antes de reiniciar para arrancar desde el disco.
              </p>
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
