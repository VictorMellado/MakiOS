// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useRef, useState } from "react";
import { api, type NetworkStatus, type WifiNetwork } from "../api";
import { usePoll } from "../hooks";

/** Wi-Fi bars icon; `level` 0-4, `off` crosses it out. */
function WifiIcon({ level, off = false }: { level: number; off?: boolean }) {
  const arcs = ["M8 13.2a.9.9 0 1 0 0-1.8.9.9 0 0 0 0 1.8Z", "M5.6 9.9a3.4 3.4 0 0 1 4.8 0", "M3.4 7.7a6.5 6.5 0 0 1 9.2 0", "M1.2 5.5a9.6 9.6 0 0 1 13.6 0"];
  return (
    <svg width="18" height="16" viewBox="0 0 16 15" fill="none" strokeWidth="1.6" strokeLinecap="round" aria-hidden>
      {arcs.map((d, i) => (
        <path
          key={i}
          d={d}
          stroke="currentColor"
          fill={i === 0 ? "currentColor" : "none"}
          opacity={off ? 0.35 : i <= level - 1 || (i === 0 && level >= 0) ? 1 : 0.28}
        />
      ))}
      {off && <path d="M2 1.5 14 13.5" stroke="currentColor" />}
    </svg>
  );
}

function EthernetIcon({ connected }: { connected: boolean }) {
  return (
    <svg width="18" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round" aria-hidden opacity={connected ? 1 : 0.35}>
      <path d="M3 4h10v7h-2v2H5v-2H3z" />
      <path d="M6 7v1.5M8 7v1.5M10 7v1.5" strokeLinecap="round" />
    </svg>
  );
}

const bars = (signal: number | null) => (signal === null ? 0 : signal >= 75 ? 4 : signal >= 50 ? 3 : signal >= 25 ? 2 : 1);

function summary(s: NetworkStatus | null): { icon: React.ReactNode; label: string } {
  if (!s) return { icon: <WifiIcon level={0} off />, label: "Red" };
  const eth = s.interfaces.find((i) => i.kind === "ethernet" && i.connected);
  if (eth) return { icon: <EthernetIcon connected />, label: `Cable (${eth.name}) · ${eth.ipv4[0] ?? "sin IP"}` };
  if (s.wifi.available && s.wifi.ssid) {
    return { icon: <WifiIcon level={bars(s.wifi.signal)} />, label: `Wi-Fi «${s.wifi.ssid}» · ${s.wifi.signal ?? "?"} %` };
  }
  if (s.wifi.available) return { icon: <WifiIcon level={0} off={!s.wifi.powered} />, label: s.wifi.powered ? "Wi-Fi sin conectar" : "Wi-Fi apagado" };
  const anyEth = s.interfaces.some((i) => i.kind === "ethernet");
  return { icon: anyEth ? <EthernetIcon connected={false} /> : <WifiIcon level={0} off />, label: "Sin conexión" };
}

/** Top-bar network indicator with the wired status and the Wi-Fi network list. */
export function NetworkMenu() {
  const { data: status, refresh } = usePoll(api.network, 5000);
  const [open, setOpen] = useState(false);
  const [networks, setNetworks] = useState<WifiNetwork[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  const wifi = status?.wifi;

  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener("pointerdown", close);
    return () => window.removeEventListener("pointerdown", close);
  }, [open]);

  // While open: scan and refresh the list periodically.
  useEffect(() => {
    if (!open || !wifi?.available || !wifi.powered) return;
    let alive = true;
    const load = () => api.wifiNetworks().then((n) => alive && setNetworks(n)).catch(() => undefined);
    api.wifiScan().catch(() => undefined).finally(load);
    const t = setInterval(load, 4000);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, [open, wifi?.available, wifi?.powered]);

  const run = async (label: string, fn: () => Promise<unknown>) => {
    setBusy(label);
    setError(null);
    try {
      await fn();
      setSelected(null);
      setPassword("");
      await refresh();
      setNetworks(await api.wifiNetworks().catch(() => networks));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  const { icon, label } = summary(status);
  const wired = status?.interfaces.filter((i) => i.kind === "ethernet") ?? [];

  return (
    <div className="netmenu" ref={ref}>
      <button className="icon-btn" aria-label={label} title={label} aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        {icon}
      </button>
      {open && (
        <div className="menu net-panel" role="dialog" aria-label="Red">
          {wired.map((i) => (
            <div key={i.name} className="net-row">
              <EthernetIcon connected={i.connected} />
              <span>
                <b>Cable</b> <span className="muted small">{i.name}</span>
              </span>
              <span className="muted small net-right">{i.connected ? (i.ipv4[0] ?? "conectando…") : "desconectado"}</span>
            </div>
          ))}

          {!wifi?.available ? (
            <p className="muted small menu-note">No se ha detectado ningún adaptador Wi-Fi.</p>
          ) : (
            <>
              <div className="net-row net-head">
                <b>Wi-Fi</b>
                <span className="muted small">{wifi.device}</span>
                <label className="switch net-right" title={wifi.powered ? "Apagar Wi-Fi" : "Encender Wi-Fi"}>
                  <input
                    type="checkbox"
                    checked={wifi.powered}
                    disabled={!!busy}
                    onChange={(e) => run("power", () => api.wifiPower(e.target.checked))}
                  />
                  <span />
                </label>
              </div>
              {wifi.powered && (
                <ul className="wifi-list">
                  {networks === null && <li className="muted small menu-note">Buscando redes…</li>}
                  {networks?.length === 0 && <li className="muted small menu-note">No se ven redes.</li>}
                  {networks?.map((n) => {
                    const isSel = selected === n.ssid;
                    const needsPass = n.security === "psk" && !n.known;
                    return (
                      <li key={n.ssid} className={`wifi-item ${n.connected ? "connected" : ""}`}>
                        <button
                          className="wifi-main"
                          disabled={!!busy}
                          onClick={() => {
                            setError(null);
                            if (n.connected) return setSelected(isSel ? null : n.ssid);
                            if (needsPass) return setSelected(isSel ? null : n.ssid);
                            run(n.ssid, () => api.wifiConnect(n.ssid));
                          }}
                        >
                          <WifiIcon level={bars(n.signal)} />
                          <span className="wifi-name">{n.ssid}</span>
                          {n.security !== "open" && (
                            <svg width="11" height="12" viewBox="0 0 11 12" aria-label="Protegida">
                              <rect x="1" y="5" width="9" height="6.5" rx="1.5" fill="currentColor" opacity=".7" />
                              <path d="M3 5V3.5a2.5 2.5 0 0 1 5 0V5" stroke="currentColor" fill="none" strokeWidth="1.4" opacity=".7" />
                            </svg>
                          )}
                          <span className="muted small net-right">
                            {busy === n.ssid ? "Conectando…" : n.connected ? "Conectada" : n.known ? "Guardada" : ""}
                          </span>
                        </button>
                        {isSel && needsPass && !n.connected && (
                          <form
                            className="wifi-form"
                            onSubmit={(e) => {
                              e.preventDefault();
                              run(n.ssid, () => api.wifiConnect(n.ssid, password));
                            }}
                          >
                            <input
                              type="password"
                              autoFocus
                              placeholder="Contraseña"
                              value={password}
                              onChange={(e) => setPassword(e.target.value)}
                              autoComplete="off"
                            />
                            <button className="btn primary small-btn" disabled={password.length < 8 || !!busy}>
                              Conectar
                            </button>
                          </form>
                        )}
                        {isSel && (n.connected || n.known) && (
                          <div className="wifi-form">
                            {n.connected && (
                              <button className="btn small-btn" disabled={!!busy} onClick={() => run("disc", api.wifiDisconnect)}>
                                Desconectar
                              </button>
                            )}
                            <button className="btn danger ghost small-btn" disabled={!!busy} onClick={() => run("forget", () => api.wifiForget(n.ssid))}>
                              Olvidar red
                            </button>
                          </div>
                        )}
                      </li>
                    );
                  })}
                </ul>
              )}
            </>
          )}
          {error && <p className="error-text small menu-note">{error}</p>}
        </div>
      )}
    </div>
  );
}
