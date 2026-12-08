// Cliente tipado de la API de makid.

export type OsFamily = "linux" | "windows" | "other";
export type VmState = "running" | "paused" | "stopping" | "shutoff" | "crashed" | "suspended" | "unknown";
export type VmAction = "start" | "shutdown" | "destroy" | "reboot" | "reset" | "pause" | "resume" | "save";
export type DisplayMode = "window" | "fullscreen";
export type LeavePolicy = "keep" | "pause" | "save";

export interface HostStatus {
  hostname: string;
  uri: string;
  libvirt_version: string;
  cpu_model: string;
  cpus: number;
  mhz: number;
  memory_kib: number;
  kvm: boolean;
  cpu_usage: number;
  memory_total_kib: number;
  memory_available_kib: number;
}

export interface VmSummary {
  uuid: string;
  name: string;
  state: VmState;
  os: OsFamily;
  vcpus: number;
  memory_mib: number;
  current_memory_mib: number;
  cpu_usage: number;
  autostart: boolean;
  persistent: boolean;
  /** Estado guardado en disco; se restaura al iniciar. */
  saved: boolean;
}

export interface Session extends VmSummary {
  display_mode: DisplayMode;
  on_leave: LeavePolicy;
  open: boolean;
}

export interface SessionsView {
  active: string | null;
  sessions: Session[];
}

export interface DiskInfo {
  device: "disk" | "cdrom" | string;
  target: string;
  source: string | null;
}

export interface GraphicsInfo {
  kind: string;
  listen: string;
  port: number | null;
}

export interface VmDetail extends VmSummary {
  disks: DiskInfo[];
  graphics: GraphicsInfo | null;
}

export interface Media {
  name: string;
  path: string;
  size_bytes: number;
}

export interface SystemInfo {
  version: string;
  hostname: string;
  live: boolean;
  installer: boolean;
  power: boolean;
  efi: boolean;
}

export interface SystemDisk {
  path: string;
  name: string;
  size_bytes: number;
  model: string;
  removable: boolean;
  in_use: boolean;
}

export interface BatteryStatus {
  present: boolean;
  percent: number | null;
  status: "charging" | "discharging" | "full" | "not-charging" | "unknown";
  charging: boolean;
  ac_online: boolean | null;
  minutes_left: number | null;
}

export interface NetInterface {
  name: string;
  kind: "ethernet" | "wifi";
  connected: boolean;
  ipv4: string[];
}

export interface WifiStatus {
  available: boolean;
  device: string | null;
  powered: boolean;
  state: string | null;
  ssid: string | null;
  signal: number | null;
  scanning: boolean;
}

export interface NetworkStatus {
  interfaces: NetInterface[];
  wifi: WifiStatus;
}

export interface WifiNetwork {
  ssid: string;
  security: "open" | "psk" | "8021x" | "wep" | string;
  signal: number;
  known: boolean;
  connected: boolean;
}

export type InstallStatus = "idle" | "running" | "done" | "failed";

export interface InstallState {
  status: InstallStatus;
  disk: string | null;
  log: string;
}

export interface CreateVmRequest {
  name: string;
  os: OsFamily;
  vcpus: number;
  memory_mib: number;
  disk_gib: number;
  iso_path?: string | null;
  start: boolean;
  uefi?: boolean;
  tpm?: boolean;
}

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {};
  if (method !== "GET") headers["X-Maki-Request"] = "1";
  if (body !== undefined) headers["Content-Type"] = "application/json";

  let res: Response;
  try {
    res = await fetch(path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  } catch {
    throw new ApiError("No se puede contactar con makid", 0);
  }
  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    try {
      const data = await res.json();
      if (data?.error) msg = data.error;
    } catch {
      /* respuesta sin JSON */
    }
    throw new ApiError(msg, res.status);
  }
  return res.status === 204 ? (undefined as T) : ((await res.json()) as T);
}

export const api = {
  host: () => request<HostStatus>("GET", "/api/host"),
  vms: () => request<VmSummary[]>("GET", "/api/vms"),
  vm: (uuid: string) => request<VmDetail>("GET", `/api/vms/${uuid}`),
  media: () => request<Media[]>("GET", "/api/media"),
  create: (req: CreateVmRequest) => request<VmDetail>("POST", "/api/vms", req),
  update: (uuid: string, req: { vcpus?: number; memory_mib?: number }) =>
    request<VmDetail>("PATCH", `/api/vms/${uuid}`, req),
  action: (uuid: string, action: VmAction) => request<void>("POST", `/api/vms/${uuid}/actions/${action}`),
  remove: (uuid: string, removeDisks: boolean) =>
    request<void>("DELETE", `/api/vms/${uuid}?remove_disks=${removeDisks}`),
  setMedia: (uuid: string, isoPath: string | null) =>
    request<VmDetail>("POST", `/api/vms/${uuid}/media`, { iso_path: isoPath }),
  system: () => request<SystemInfo>("GET", "/api/system"),
  disks: () => request<SystemDisk[]>("GET", "/api/system/disks"),
  installState: () => request<InstallState>("GET", "/api/system/install"),
  install: (req: { disk: string; confirm: string; hostname: string; root_password: string }) =>
    request<InstallState>("POST", "/api/system/install", req),
  battery: () => request<BatteryStatus>("GET", "/api/system/battery"),
  network: () => request<NetworkStatus>("GET", "/api/network"),
  wifiNetworks: () => request<WifiNetwork[]>("GET", "/api/network/wifi/networks"),
  wifiScan: () => request<void>("POST", "/api/network/wifi/scan"),
  wifiConnect: (ssid: string, passphrase?: string) =>
    request<void>("POST", "/api/network/wifi/connect", { ssid, passphrase }),
  wifiDisconnect: () => request<void>("POST", "/api/network/wifi/disconnect"),
  wifiForget: (ssid: string) => request<void>("POST", "/api/network/wifi/forget", { ssid }),
  wifiPower: (on: boolean) => request<void>("POST", "/api/network/wifi/power", { on }),
  power: (action: "reboot" | "poweroff") => request<void>("POST", "/api/system/power", { action }),
  sessions: () => request<SessionsView>("GET", "/api/sessions"),
  activate: (uuid: string) => request<SessionsView>("POST", `/api/sessions/${uuid}/activate`),
  home: () => request<SessionsView>("POST", "/api/sessions/home"),
  closeSession: (uuid: string) => request<SessionsView>("POST", `/api/sessions/${uuid}/close`),
  updateSession: (uuid: string, req: { display_mode?: DisplayMode; on_leave?: LeavePolicy }) =>
    request<SessionsView>("PATCH", `/api/sessions/${uuid}`, req),
  consoleUrl: (uuid: string) => {
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    return `${proto}//${location.host}/api/vms/${uuid}/console`;
  },
};

export const STATE_LABEL: Record<VmState, string> = {
  running: "En ejecución",
  paused: "En pausa",
  stopping: "Apagándose",
  shutoff: "Apagada",
  crashed: "Bloqueada",
  suspended: "Suspendida",
  unknown: "Desconocido",
};

export const LEAVE_LABEL: Record<LeavePolicy, string> = {
  keep: "Seguir en ejecución",
  pause: "Pausar",
  save: "Guardar en disco y liberar recursos",
};

export const MODE_LABEL: Record<DisplayMode, string> = { window: "Ventana", fullscreen: "Pantalla completa" };

export const OS_LABEL: Record<OsFamily, string> = { linux: "Linux", windows: "Windows", other: "Otro" };

export function formatMib(mib: number): string {
  return mib >= 1024 ? `${(mib / 1024).toFixed(mib % 1024 === 0 ? 0 : 1)} GiB` : `${mib} MiB`;
}

export function formatBytes(b: number): string {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let i = 0;
  while (b >= 1024 && i < units.length - 1) {
    b /= 1024;
    i++;
  }
  return `${b.toFixed(i >= 3 ? 1 : 0)} ${units[i]}`;
}
