// SPDX-License-Identifier: GPL-3.0-or-later
import { api } from "../api";
import { usePoll } from "../hooks";

function formatMinutes(min: number): string {
  const h = Math.floor(min / 60);
  const m = min % 60;
  return h > 0 ? `${h} h ${m} min` : `${m} min`;
}

/** Laptop battery: percentage drawn inside the battery, bolt while charging. */
export function BatteryIndicator() {
  const { data: b } = usePoll(api.battery, 20000);
  if (!b?.present || b.percent === null) return null;

  const pct = Math.max(0, Math.min(100, b.percent));
  const low = pct <= 15 && !b.charging && b.status !== "full";
  const level = b.charging ? "charging" : low ? "low" : pct <= 30 ? "mid" : "ok";
  const label =
    b.status === "full"
      ? "Batería completa"
      : b.charging
        ? `Cargando: ${pct} %${b.minutes_left ? ` · llena en ${formatMinutes(b.minutes_left)}` : ""}`
        : b.status === "not-charging"
          ? `${pct} % · enchufado, sin cargar`
          : `${pct} %${b.minutes_left ? ` · quedan ${formatMinutes(b.minutes_left)}` : ""}`;

  return (
    <div className={`battery battery-${level}`} title={label} role="img" aria-label={label}>
      <div className="battery-body">
        <div className="battery-fill" style={{ width: `${pct}%` }} />
        <span className="battery-text">{pct}</span>
      </div>
      <div className="battery-tip" />
      {b.charging && (
        <svg className="battery-bolt" width="12" height="14" viewBox="0 0 12 14" aria-hidden>
          <path d="M7 0 1 8h4l-1 6 6-8H6l1-6Z" fill="currentColor" />
        </svg>
      )}
    </div>
  );
}
