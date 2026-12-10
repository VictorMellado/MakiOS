// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useState } from "react";
import { api, formatBytes, formatMib, type HostStatus, type Media, type OsFamily, type VmDetail } from "../api";

interface Props {
  host: HostStatus | null;
  /** Name of the VM in performance mode, if any: new VMs cannot start meanwhile. */
  perfActive: string | null;
  onGetMedia: () => void;
  onClose: () => void;
  onCreated: (vm: VmDetail) => void;
}

const MEMORY_STEPS = [512, 1024, 2048, 4096, 6144, 8192, 12288, 16384, 24576, 32768, 65536];

/** Formulario de creación de una máquina virtual. */
export function CreateVmDialog({ host, perfActive, onGetMedia, onClose, onCreated }: Props) {
  const hostCpus = host?.cpus ?? 4;
  const hostMemMib = Math.floor((host?.memory_total_kib ?? 8 * 1024 * 1024) / 1024);

  // Recommended resources per OS family (clamped to the host).
  const preset = (o: OsFamily) => {
    const p = o === "windows" ? { vcpus: 4, memory: 8192, disk: 64 } : { vcpus: 2, memory: 2048, disk: 20 };
    return { vcpus: Math.min(p.vcpus, hostCpus), memory: Math.min(p.memory, hostMemMib), disk: p.disk };
  };
  const [name, setName] = useState("");
  const [os, setOs] = useState<OsFamily>("linux");
  const [vcpus, setVcpus] = useState(preset("linux").vcpus);
  const [memory, setMemory] = useState(preset("linux").memory);
  const [disk, setDisk] = useState(preset("linux").disk);
  // Values the user changed by hand are kept when switching OS.
  const [touched, setTouched] = useState({ vcpus: false, memory: false, disk: false });
  const [iso, setIso] = useState("");
  const [start, setStart] = useState(!perfActive);
  const [uefi, setUefi] = useState(false);
  const [tpm, setTpm] = useState(false);
  const [media, setMedia] = useState<Media[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Refreshed periodically: ISOs may be downloading in the images dialog.
  useEffect(() => {
    const load = () => api.media().then(setMedia).catch(() => setMedia([]));
    load();
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  }, []);

  // Each OS family gets its recommended values, except those edited by hand.
  const pickOs = (value: OsFamily) => {
    setOs(value);
    setUefi(value === "windows");
    setTpm(value === "windows");
    const p = preset(value);
    if (!touched.vcpus) setVcpus(p.vcpus);
    if (!touched.memory) setMemory(p.memory);
    if (!touched.disk) setDisk(p.disk);
  };

  const memorySteps = MEMORY_STEPS.filter((m) => m <= hostMemMib);
  const nameValid = /^[A-Za-z0-9_-][A-Za-z0-9_.-]{0,63}$/.test(name);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const vm = await api.create({ name, os, vcpus, memory_mib: memory, disk_gib: disk, iso_path: iso || null, start: start && !perfActive, uefi, tpm });
      onCreated(vm);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !busy && onClose()}>
      <form className="modal" onSubmit={submit}>
        <h2>Nueva máquina virtual</h2>

        <label className="field">
          <span>Nombre</span>
          <input
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="p. ej. fedora-trabajo"
            aria-invalid={name.length > 0 && !nameValid}
          />
          {name.length > 0 && !nameValid && <small className="error-text">Letras, números, «-», «_» o «.»; máx. 64.</small>}
        </label>

        <div className="field">
          <span>Sistema</span>
          <div className="segmented">
            {(["linux", "windows", "other"] as OsFamily[]).map((o) => (
              <button type="button" key={o} className={os === o ? "active" : ""} onClick={() => pickOs(o)}>
                {o === "linux" ? "Linux" : o === "windows" ? "Windows" : "Otro"}
              </button>
            ))}
          </div>
        </div>

        <label className="field">
          <span>
            vCPU <b>{vcpus}</b> <small className="muted">de {hostCpus}</small>
          </span>
          <input type="range" min={1} max={hostCpus} value={vcpus} onChange={(e) => {
              setVcpus(+e.target.value);
              setTouched((t) => ({ ...t, vcpus: true }));
            }} />
        </label>

        <label className="field">
          <span>
            Memoria <b>{formatMib(memory)}</b> <small className="muted">de {formatMib(hostMemMib)}</small>
          </span>
          <input
            type="range"
            min={0}
            max={Math.max(memorySteps.length - 1, 0)}
            value={Math.max(memorySteps.indexOf(memory), 0)}
            onChange={(e) => {
              setMemory(memorySteps[+e.target.value]);
              setTouched((t) => ({ ...t, memory: true }));
            }}
          />
        </label>

        <label className="field">
          <span>Disco (GiB)</span>
          <input type="number" min={1} max={16384} value={disk} onChange={(e) => {
              setDisk(+e.target.value);
              setTouched((t) => ({ ...t, disk: true }));
            }} />
        </label>

        <label className="field">
          <span>Imagen de instalación</span>
          <select value={iso} onChange={(e) => setIso(e.target.value)}>
            <option value="">Sin imagen (arrancar desde disco)</option>
            {media.map((m) => (
              <option key={m.path} value={m.path}>
                {m.name} · {formatBytes(m.size_bytes)}
              </option>
            ))}
          </select>
          <small className="muted">
            {media.length === 0 ? "Todavía no hay ISOs. " : ""}
            <button type="button" className="link" onClick={onGetMedia}>
              Conseguir imágenes (descargar o desde USB)…
            </button>
          </small>
        </label>

        <label className="check">
          <input type="checkbox" checked={start && !perfActive} disabled={!!perfActive} onChange={(e) => setStart(e.target.checked)} />
          Iniciar al crear
        </label>
        {perfActive && (
          <small className="muted">«{perfActive}» está en modo rendimiento: la nueva VM se creará apagada.</small>
        )}

        <details className="advanced">
          <summary>Firmware</summary>
          <label className="check">
            <input type="checkbox" checked={uefi} onChange={(e) => setUefi(e.target.checked)} />
            UEFI {os === "windows" && "con arranque seguro"}
          </label>
          <label className="check">
            <input type="checkbox" checked={tpm} onChange={(e) => setTpm(e.target.checked)} />
            TPM 2.0 emulado
          </label>
          {os === "windows" && <small className="muted">Windows 11 necesita UEFI con arranque seguro y TPM 2.0.</small>}
        </details>
        {error && <p className="error-text">{error}</p>}

        <div className="modal-actions">
          <button type="button" className="btn ghost" onClick={onClose} disabled={busy}>
            Cancelar
          </button>
          <button type="submit" className="btn primary" disabled={busy || !nameValid || disk < 1}>
            {busy ? "Creando…" : "Crear"}
          </button>
        </div>
      </form>
    </div>
  );
}
