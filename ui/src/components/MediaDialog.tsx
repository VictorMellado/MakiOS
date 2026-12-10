// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useState } from "react";
import { api, formatBytes, type CatalogEntry, type Media, type Transfer, type UsbIso } from "../api";
import { usePoll } from "../hooks";

type Tab = "catalog" | "url" | "usb" | "local";

interface Props {
  live: boolean;
  onClose: () => void;
}

const STATUS_LABEL: Record<Transfer["status"], string> = {
  resolving: "Buscando la última versión…",
  downloading: "Descargando",
  copying: "Copiando desde USB",
  done: "Lista",
  failed: "Error",
  cancelled: "Cancelada",
};

/** Getting installation images: catalog, any URL, USB drives, and the local list. */
export function MediaDialog({ live, onClose }: Props) {
  const [tab, setTab] = useState<Tab>("catalog");
  const [catalog, setCatalog] = useState<CatalogEntry[]>([]);
  const [manual, setManual] = useState<string | null>(null);
  const [url, setUrl] = useState("");
  const [usb, setUsb] = useState<UsbIso[] | null>(null);
  const [scanning, setScanning] = useState(false);
  const [local, setLocal] = useState<Media[]>([]);
  const [error, setError] = useState<string | null>(null);
  const transfers = usePoll(api.transfers, 1000);

  const refreshLocal = () => api.media().then(setLocal).catch(() => setLocal([]));
  useEffect(() => {
    api.catalog().then(setCatalog).catch(() => setCatalog([]));
    refreshLocal();
  }, []);
  // New ISOs appear in the local list as soon as they finish.
  const doneCount = transfers.data?.filter((t) => t.status === "done").length ?? 0;
  useEffect(() => {
    refreshLocal();
  }, [doneCount]);

  const run = async (fn: () => Promise<unknown>) => {
    setError(null);
    try {
      await fn();
      transfers.refresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  const scanUsb = async () => {
    setScanning(true);
    setError(null);
    try {
      setUsb(await api.usbIsos());
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setScanning(false);
    }
  };

  const active = transfers.data ?? [];

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal wide media-dialog">
        <h2>Imágenes de instalación (ISO)</h2>
        {live && (
          <p className="note">
            Estás en modo live: las ISOs se guardan en la memoria RAM y se pierden al apagar. Instala MakiOS en el disco
            para conservarlas.
          </p>
        )}

        <div className="segmented">
          {(
            [
              ["catalog", "Catálogo"],
              ["url", "Desde URL"],
              ["usb", "Desde USB"],
              ["local", `En este equipo (${local.length})`],
            ] as [Tab, string][]
          ).map(([t, label]) => (
            <button key={t} type="button" className={tab === t ? "active" : ""} onClick={() => setTab(t)}>
              {label}
            </button>
          ))}
        </div>

        {tab === "catalog" && (
          <ul className="catalog">
            {catalog.map((c) => (
              <li key={c.id}>
                <span className="catalog-text">
                  <b>{c.name}</b>
                  <small className="muted">
                    {c.description} · ~{c.approx_size_gb.toLocaleString("es-ES")} GB
                  </small>
                </span>
                {c.manual ? (
                  <button className="btn small-btn" onClick={() => setManual(manual === c.id ? null : c.id)}>
                    Cómo conseguirla
                  </button>
                ) : (
                  <button className="btn primary small-btn" onClick={() => run(() => api.download({ catalog_id: c.id }))}>
                    Descargar
                  </button>
                )}
                {manual === c.id && <p className="note catalog-manual">{c.manual}</p>}
              </li>
            ))}
          </ul>
        )}

        {tab === "url" && (
          <form
            className="field"
            onSubmit={(e) => {
              e.preventDefault();
              run(() => api.download({ url })).then(() => setUrl(""));
            }}
          >
            <span>Dirección de la ISO</span>
            <div className="url-row">
              <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://…/sistema.iso" />
              <button className="btn primary" disabled={!/^https?:\/\/\S+$/.test(url.trim())}>
                Descargar
              </button>
            </div>
            <small className="muted">Sirve cualquier enlace directo a un archivo .iso (también los temporales de Microsoft).</small>
          </form>
        )}

        {tab === "usb" && (
          <div className="field">
            <div className="url-row">
              <button className="btn primary" onClick={scanUsb} disabled={scanning}>
                {scanning ? "Buscando…" : "Buscar ISOs en los USB conectados"}
              </button>
              <button className="btn ghost" onClick={() => run(api.usbEject).then(() => setUsb(null))}>
                Expulsar USB
              </button>
            </div>
            {usb && usb.length === 0 && <p className="muted small">No se ha encontrado ninguna ISO en los USB conectados.</p>}
            <ul className="catalog">
              {usb?.map((u) => (
                <li key={u.path}>
                  <span className="catalog-text">
                    <b>{u.name}</b>
                    <small className="muted">
                      {u.device} · {formatBytes(u.size_bytes)}
                    </small>
                  </span>
                  <button className="btn primary small-btn" onClick={() => run(() => api.usbImport(u.path))}>
                    Copiar a MakiOS
                  </button>
                </li>
              ))}
            </ul>
            <small className="muted">Las ISOs se copian, así que luego puedes retirar el USB (pulsa antes «Expulsar USB»).</small>
          </div>
        )}

        {tab === "local" && (
          <ul className="catalog">
            {local.length === 0 && <li className="muted small">Todavía no hay ninguna ISO.</li>}
            {local.map((m) => (
              <li key={m.path}>
                <span className="catalog-text">
                  <b>{m.name}</b>
                  <small className="muted">{formatBytes(m.size_bytes)}</small>
                </span>
                <button className="btn danger ghost small-btn" onClick={() => run(() => api.deleteIso(m.path)).then(refreshLocal)}>
                  Borrar
                </button>
              </li>
            ))}
          </ul>
        )}

        {active.length > 0 && (
          <div className="transfers">
            <h4>Transferencias</h4>
            {active.map((t) => {
              const pct = t.total_bytes ? Math.min(100, (t.done_bytes * 100) / t.total_bytes) : null;
              const running = t.status === "resolving" || t.status === "downloading" || t.status === "copying";
              return (
                <div key={t.id} className={`transfer transfer-${t.status}`}>
                  <div className="transfer-head">
                    <b>{t.name}</b>
                    <span className="muted small">
                      {STATUS_LABEL[t.status]}
                      {running && t.done_bytes > 0 && ` · ${formatBytes(t.done_bytes)}${t.total_bytes ? ` de ${formatBytes(t.total_bytes)}` : ""}`}
                    </span>
                    {running && (
                      <button className="link" onClick={() => run(() => api.cancelTransfer(t.id))}>
                        Cancelar
                      </button>
                    )}
                  </div>
                  {running &&
                    (pct === null ? (
                      <div className="progress-indeterminate" />
                    ) : (
                      <div className="meter-track">
                        <div className="meter-fill" style={{ width: `${pct}%` }} />
                      </div>
                    ))}
                  {t.error && <small className="error-text">{t.error}</small>}
                </div>
              );
            })}
            <button className="link" onClick={() => run(api.clearTransfers)}>
              Quitar las terminadas
            </button>
          </div>
        )}

        {error && <p className="error-text">{error}</p>}
        <div className="modal-actions">
          <button className="btn ghost" onClick={onClose}>
            Cerrar
          </button>
        </div>
      </div>
    </div>
  );
}
