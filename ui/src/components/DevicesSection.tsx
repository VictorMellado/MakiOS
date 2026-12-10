// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useState } from "react";
import { api, type HostDev, type HostDevices, type VmDetail } from "../api";

interface Props {
  vm: VmDetail;
  onChanged: () => void;
}

const KIND_LABEL: Record<string, string> = {
  gpu: "Tarjeta gráfica",
  audio: "Audio",
  usb: "Controlador USB",
  network: "Red",
  storage: "Almacenamiento",
  other: "Otro",
};

function devLabel(d: HostDev, host: HostDevices | null): string {
  if (d.type === "pci") {
    const p = host?.pci.find((x) => x.address === d.address);
    return p ? `${p.name ?? KIND_LABEL[p.kind]} (${d.address})` : `PCI ${d.address}`;
  }
  const u = host?.usb.find((x) => x.vendor_id === d.vendor_id && x.product_id === d.product_id);
  return u ? `${u.manufacturer ?? ""} ${u.product ?? ""}`.trim() || `USB ${d.vendor_id}:${d.product_id}` : `USB ${d.vendor_id}:${d.product_id}`;
}

/** Host devices (GPU/PCI and USB) given to the VM. */
export function DevicesSection({ vm, onChanged }: Props) {
  const [host, setHost] = useState<HostDevices | null>(null);
  const [picking, setPicking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [needsForce, setNeedsForce] = useState<HostDev | null>(null);
  const [warnings, setWarnings] = useState<string[]>([]);
  const off = vm.state === "shutoff" || vm.state === "crashed";

  useEffect(() => {
    api.hostDevices().then(setHost).catch(() => setHost(null));
  }, [vm.hostdevs.length, picking]);

  const attach = async (dev: HostDev, force = false) => {
    setBusy(true);
    setError(null);
    setNeedsForce(null);
    try {
      const r = await api.attachDevice(vm.uuid, dev, force);
      setWarnings(r.warnings);
      setPicking(false);
      onChanged();
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      setError(msg);
      if (msg.includes("Confírmalo")) setNeedsForce(dev);
    } finally {
      setBusy(false);
    }
  };

  const detach = async (dev: HostDev) => {
    setBusy(true);
    setError(null);
    try {
      await api.detachDevice(vm.uuid, dev);
      setWarnings([]);
      onChanged();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="devices">
      {vm.hostdevs.length === 0 && <p className="muted small">Sin dispositivos del equipo asignados.</p>}
      <ul className="disks">
        {vm.hostdevs.map((d) => (
          <li key={d.type === "pci" ? d.address : `${d.vendor_id}:${d.product_id}`}>
            <span className="tag">{d.type === "pci" ? "PCI" : "USB"}</span>
            <span className="path">{devLabel(d, host)}</span>
            <span className="disk-actions">
              <button className="link" disabled={busy || (d.type === "pci" && !off)} onClick={() => detach(d)} title={d.type === "pci" && !off ? "Apaga la VM primero" : ""}>
                Quitar
              </button>
            </span>
          </li>
        ))}
      </ul>
      {warnings.map((w) => (
        <p key={w} className="note">
          {w}
        </p>
      ))}

      {!picking ? (
        <button className="btn ghost" onClick={() => setPicking(true)}>
          Asignar dispositivo del equipo…
        </button>
      ) : (
        <div className="device-picker">
          {!host ? (
            <p className="muted">Leyendo dispositivos…</p>
          ) : (
            <>
              <h4>Tarjetas gráficas y PCI</h4>
              {!host.iommu && (
                <p className="note">
                  El IOMMU está desactivado en este equipo, así que no se pueden pasar dispositivos PCI. Actívalo en la
                  BIOS/UEFI (Intel VT-d o AMD-Vi).
                </p>
              )}
              {!off && <p className="muted small">Apaga la VM para asignarle dispositivos PCI.</p>}
              <ul className="dev-list">
                {host.pci
                  .filter((p) => p.kind !== "usb")
                  .map((p) => (
                    <li key={p.address}>
                      <span className="tag">{KIND_LABEL[p.kind]}</span>
                      <span className="dev-name">
                        {p.name ?? `${p.vendor_id}:${p.device_id}`}
                        <small className="muted">
                          {" "}
                          {p.vendor} · {p.address}
                          {p.iommu_group !== null && ` · grupo ${p.iommu_group}`}
                          {p.driver && ` · ${p.driver}`}
                        </small>
                      </span>
                      {p.boot_vga && <span className="badge warn" title="Es la que usa el escritorio de este equipo">pantalla del equipo</span>}
                      {p.assigned_to ? (
                        <span className="muted small">en «{p.assigned_to}»</span>
                      ) : (
                        <button className="btn small-btn" disabled={busy || !host.iommu || !off} onClick={() => attach({ type: "pci", address: p.address })}>
                          Asignar
                        </button>
                      )}
                    </li>
                  ))}
              </ul>

              <h4>USB</h4>
              <ul className="dev-list">
                {host.usb.length === 0 && <li className="muted small">No hay dispositivos USB conectados.</li>}
                {host.usb.map((u) => (
                  <li key={`${u.bus}-${u.device}`}>
                    <span className="tag">USB</span>
                    <span className="dev-name">
                      {u.product ?? `${u.vendor_id}:${u.product_id}`}
                      <small className="muted">
                        {" "}
                        {u.manufacturer} · {u.vendor_id}:{u.product_id}
                      </small>
                    </span>
                    {u.input && <span className="badge warn" title="Teclado, ratón o mando">entrada</span>}
                    {u.assigned_to ? (
                      <span className="muted small">en «{u.assigned_to}»</span>
                    ) : (
                      <button className="btn small-btn" disabled={busy} onClick={() => attach({ type: "usb", vendor_id: u.vendor_id, product_id: u.product_id })}>
                        Asignar
                      </button>
                    )}
                  </li>
                ))}
              </ul>
            </>
          )}
          {error && <p className="error-text">{error}</p>}
          <div className="modal-actions">
            {needsForce && (
              <button className="btn danger" disabled={busy} onClick={() => attach(needsForce, true)}>
                Asignar de todos modos
              </button>
            )}
            <button
              className="btn ghost"
              onClick={() => {
                setPicking(false);
                setError(null);
                setNeedsForce(null);
              }}
            >
              Cerrar
            </button>
          </div>
        </div>
      )}
      {!picking && error && <p className="error-text">{error}</p>}
    </div>
  );
}
