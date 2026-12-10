// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useRef, useState } from "react";
import { api, formatMib, type HostStatus, type Session, type SystemInfo } from "../api";
import { useClock } from "../hooks";
import { BatteryIndicator } from "./BatteryIndicator";
import { NetworkMenu } from "./NetworkMenu";
import { OsIcon } from "./OsIcon";
import { Meter } from "./VmDetailPanel";

export type HomeView = "launcher" | "admin";

interface Props {
  host: HostStatus | null;
  view: HomeView;
  onView: (v: HomeView) => void;
  dock: Session[];
  active: string | null;
  onActivate: (uuid: string) => void;
  onHome: () => void;
  system: SystemInfo | null;
  perfVm: string | null;
  onInstall: () => void;
}

/** Desktop top panel: navigation, open sessions (dock), host status and clock. */
export function TopPanel({ host: h, view, onView, dock, active, onActivate, onHome, system, perfVm, onInstall }: Props) {
  const now = useClock();
  const memUsedPct = h ? ((h.memory_total_kib - h.memory_available_kib) * 100) / h.memory_total_kib : 0;

  return (
    <header className="topbar">
      <button className="brand" onClick={onHome} title="Escritorio (Ctrl+Alt+0)">
        <img src="/maki.svg" alt="" width={30} height={30} />
        <span>
          Maki<em>OS</em>
        </span>
      </button>
      <nav className="tabs">
        <button className={view === "launcher" ? "active" : ""} onClick={() => onView("launcher")}>
          Sistemas
        </button>
        <button className={view === "admin" ? "active" : ""} onClick={() => onView("admin")}>
          Administrar
        </button>
      </nav>

      <div className="dock" aria-label="Sesiones abiertas">
        {dock.map((s) => (
          <button key={s.uuid} className={`dock-item ${s.uuid === active ? "current" : ""}`} onClick={() => onActivate(s.uuid)}>
            <OsIcon os={s.os} size={18} />
            {s.name}
            <span className={`dot dot-${s.state}`} />
          </button>
        ))}
      </div>

      {h && (
        <div className="host">
          <span className={`badge ${h.kvm ? "ok" : "warn"}`} title={h.kvm ? "Aceleración por hardware" : "Emulación pura (lenta)"}>
            {h.kvm ? "KVM" : "Sin KVM"}
          </span>
          <div className="host-meter" title={`${h.cpus} hilos · ${h.cpu_model}`}>
            <span>CPU</span>
            <Meter value={h.cpu_usage} label={`${h.cpu_usage.toFixed(0)} %`} />
          </div>
          <div className="host-meter">
            <span>RAM</span>
            <Meter
              value={memUsedPct}
              label={`${formatMib(Math.round((h.memory_total_kib - h.memory_available_kib) / 1024))} / ${formatMib(Math.round(h.memory_total_kib / 1024))}`}
            />
          </div>
        </div>
      )}
      {perfVm && (
        <span className="perf-chip" title="Esta VM tiene núcleos exclusivos y prioridad máxima">
          ⚡ {perfVm}
        </span>
      )}
      {system?.live && (
        <div className="live">
          <span className="badge warn" title="Funcionando desde la memoria: los cambios se pierden al apagar">
            LIVE
          </span>
          {system.installer && (
            <button className="btn primary small-btn" onClick={onInstall}>
              Instalar en disco
            </button>
          )}
        </div>
      )}
      <div className="tray">
        <NetworkMenu />
        <BatteryIndicator />
      </div>
      <time className="clock">{now.toLocaleTimeString("es-ES", { hour: "2-digit", minute: "2-digit", hour12: false })}</time>
      <PowerMenu system={system} />
    </header>
  );
}

/** Menu with system information and power actions. */
function PowerMenu({ system }: { system: SystemInfo | null }) {
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener("pointerdown", close);
    return () => window.removeEventListener("pointerdown", close);
  }, [open]);

  const act = async (action: "reboot" | "poweroff") => {
    try {
      await api.power(action);
      setError(action === "reboot" ? "Reiniciando…" : "Apagando…");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  return (
    <div className="power" ref={ref}>
      <button className="power-btn" aria-label="Sistema" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden>
          <path d="M8 1.5v6M4.3 3.8a5.5 5.5 0 1 0 7.4 0" />
        </svg>
      </button>
      {open && (
        <div className="menu" role="menu">
          <div className="menu-head">
            <b className="menu-brand">
              <img src="/maki.svg" alt="" width={22} height={22} />
              MakiOS {system?.version}
            </b>
            <span className="muted small">
              {system?.hostname} · {system?.live ? "live" : "instalado"} · {system?.efi ? "UEFI" : "BIOS"}
            </span>
          </div>
          {system?.power ? (
            <>
              <button role="menuitem" onClick={() => act("reboot")}>
                Reiniciar
              </button>
              <button role="menuitem" onClick={() => act("poweroff")}>
                Apagar
              </button>
            </>
          ) : (
            <p className="muted small menu-note">Apagar y reiniciar no están disponibles en este entorno.</p>
          )}
          {error && <p className="small menu-note">{error}</p>}
        </div>
      )}
    </div>
  );
}
