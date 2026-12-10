// SPDX-License-Identifier: GPL-3.0-or-later
//! Network status and Wi-Fi management.
//!
//! Wired links are read from sysfs. Wi-Fi goes through iwd's D-Bus API
//! (`net.connman.iwd`); IP configuration is left to dhcpcd. makid registers
//! itself as iwd's credential agent: when iwd asks for a passphrase
//! (`RequestPassphrase`) it gets the one the user just typed. iwd stores the
//! network itself, and only if the connection succeeds.

use std::collections::HashMap;
use std::ffi::CStr;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::Connection;

use crate::error::{ApiError, ApiResult};

const IWD: &str = "net.connman.iwd";
const I_DEVICE: &str = "net.connman.iwd.Device";
const I_STATION: &str = "net.connman.iwd.Station";
const I_NETWORK: &str = "net.connman.iwd.Network";
const I_KNOWN: &str = "net.connman.iwd.KnownNetwork";
const AGENT_PATH: &str = "/org/makios/IwdAgent";

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

#[derive(Debug, Serialize)]
pub struct Interface {
    pub name: String,
    /// `ethernet` or `wifi`.
    pub kind: &'static str,
    pub connected: bool,
    pub ipv4: Vec<String>,
}

#[derive(Debug, Serialize, Default)]
pub struct WifiStatus {
    /// An iwd-managed Wi-Fi adapter exists.
    pub available: bool,
    pub device: Option<String>,
    pub powered: bool,
    /// iwd station state: connected, disconnected, connecting, ...
    pub state: Option<String>,
    pub ssid: Option<String>,
    /// Signal quality 0-100 of the connected network.
    pub signal: Option<u8>,
    pub scanning: bool,
}

#[derive(Debug, Serialize)]
pub struct NetworkStatus {
    pub interfaces: Vec<Interface>,
    pub wifi: WifiStatus,
}

#[derive(Debug, Serialize)]
pub struct WifiNetwork {
    pub ssid: String,
    /// `open`, `psk`, `8021x` or `wep`.
    pub security: String,
    pub signal: u8,
    pub known: bool,
    pub connected: bool,
}

#[derive(Debug, Deserialize)]
pub struct ConnectRequest {
    pub ssid: String,
    #[serde(default)]
    pub passphrase: Option<String>,
}

/// Passphrases waiting to be handed to iwd, by network object path.
type Pending = Arc<std::sync::Mutex<HashMap<String, String>>>;

/// iwd credential agent (`net.connman.iwd.Agent`).
struct Agent {
    pending: Pending,
}

#[zbus::interface(name = "net.connman.iwd.Agent")]
impl Agent {
    fn release(&self) {}

    fn request_passphrase(&self, network: OwnedObjectPath) -> zbus::fdo::Result<String> {
        self.pending
            .lock()
            .unwrap()
            .get(network.as_str())
            .cloned()
            .ok_or_else(|| zbus::fdo::Error::Failed("no hay contraseña para esta red".into()))
    }

    fn cancel(&self, _reason: String) {}
}

pub struct Network {
    sys_net: PathBuf,
    bus: Mutex<Option<Connection>>,
    pending: Pending,
}

/// dBm×100 (iwd) → 0-100 quality (−100 dBm = 0 %, −50 dBm = 100 %).
fn signal_quality(dbm100: i16) -> u8 {
    let dbm = dbm100 as i32 / 100;
    ((dbm + 100) * 2).clamp(0, 100) as u8
}

fn valid_passphrase(p: &str) -> bool {
    (8..=64).contains(&p.chars().count()) && !p.chars().any(|c| c.is_control())
}

fn prop_str(props: &Props, key: &str) -> Option<String> {
    props.get(key).and_then(|v| <&str>::try_from(v).ok()).map(str::to_string)
}

fn prop_bool(props: &Props, key: &str) -> Option<bool> {
    props.get(key).and_then(|v| bool::try_from(v).ok())
}

fn prop_path(props: &Props, key: &str) -> Option<String> {
    props.get(key).and_then(|v| <&ObjectPath>::try_from(v).ok()).map(|p| p.to_string())
}

fn read_trim(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// IPv4 addresses per interface name.
fn ipv4_addresses() -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    // SAFETY: standard getifaddrs/freeifaddrs usage; pointers are only read
    // while the list is alive and checked for null before dereferencing.
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return map;
        }
        let mut p = ifap;
        while !p.is_null() {
            let ifa = &*p;
            if !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET {
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
                map.entry(name).or_default().push(ip.to_string());
            }
            p = ifa.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    map
}

fn map_iwd_error(e: zbus::Error, what: &str) -> ApiError {
    match &e {
        zbus::Error::MethodError(name, msg, _) => {
            let name = name.as_str();
            let detail = msg.clone().unwrap_or_default();
            match name {
                "net.connman.iwd.Failed" | "net.connman.iwd.InvalidFormat" => {
                    ApiError::BadRequest(format!("{what}: no se pudo conectar (¿contraseña incorrecta?)"))
                }
                "net.connman.iwd.NotFound" => ApiError::NotFound(format!("{what}: red no encontrada")),
                "net.connman.iwd.Busy" | "net.connman.iwd.InProgress" | "net.connman.iwd.AlreadyExists" => {
                    ApiError::Conflict(format!("{what}: operación en curso"))
                }
                "net.connman.iwd.NotAvailable" => ApiError::Conflict(format!("{what}: Wi-Fi no disponible")),
                _ => ApiError::Internal(format!("{what}: {name} {detail}")),
            }
        }
        _ => ApiError::Internal(format!("{what}: {e}")),
    }
}

impl Network {
    pub fn new() -> Self {
        let env = |k: &str, d: &str| std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.into());
        Self {
            sys_net: env("MAKID_SYS_NET", "/sys/class/net").into(),
            bus: Mutex::new(None),
            pending: Pending::default(),
        }
    }

    async fn bus(&self) -> Option<Connection> {
        let mut guard = self.bus.lock().await;
        if guard.is_none() {
            let conn = Connection::system().await.ok()?;
            let agent = Agent { pending: self.pending.clone() };
            if let Err(e) = conn.object_server().at(AGENT_PATH, agent).await {
                tracing::warn!("no se pudo publicar el agente de iwd: {e}");
            }
            *guard = Some(conn);
        }
        guard.clone()
    }

    /// (Re-)registers makid as iwd's agent; harmless if already registered.
    async fn register_agent(&self, bus: &Connection) {
        let path = ObjectPath::from_static_str_unchecked(AGENT_PATH);
        if let Err(e) = bus
            .call_method(Some(IWD), "/net/connman/iwd", Some("net.connman.iwd.AgentManager"), "RegisterAgent", &(path,))
            .await
        {
            if !matches!(&e, zbus::Error::MethodError(n, _, _) if n.as_str() == "net.connman.iwd.AlreadyExists") {
                tracing::warn!("no se pudo registrar el agente de iwd: {e}");
            }
        }
    }

    async fn objects(&self) -> Option<(Connection, Objects)> {
        let bus = self.bus().await?;
        let reply = bus
            .call_method(Some(IWD), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())
            .await
            .ok()?;
        let objects: Objects = reply.body().deserialize().ok()?;
        Some((bus, objects))
    }

    /// First iwd station-mode device: (path, device props, station props if powered).
    fn station(objects: &Objects) -> Option<(String, &Props, Option<&Props>)> {
        let mut devices: Vec<_> = objects
            .iter()
            .filter_map(|(path, ifaces)| ifaces.get(I_DEVICE).map(|d| (path.to_string(), d, ifaces.get(I_STATION))))
            .filter(|(_, d, _)| prop_str(d, "Mode").as_deref().unwrap_or("station") == "station")
            .collect();
        devices.sort_by(|a, b| a.0.cmp(&b.0));
        devices.into_iter().next()
    }

    async fn call(&self, bus: &Connection, path: &str, iface: &str, method: &str, what: &str) -> ApiResult<()> {
        let fut = bus.call_method(Some(IWD), path, Some(iface), method, &());
        match tokio::time::timeout(Duration::from_secs(40), fut).await {
            Ok(r) => r.map(|_| ()).map_err(|e| map_iwd_error(e, what)),
            Err(_) => Err(ApiError::Internal(format!("{what}: tiempo de espera agotado"))),
        }
    }

    fn wired(&self, ips: &HashMap<String, Vec<String>>) -> Vec<Interface> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.sys_net) else { return out };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let dir = e.path();
            // Physical NICs only: virtual ones (lo, bridges, taps, veth) have no `device`.
            if !dir.join("device").exists() {
                continue;
            }
            let wifi = dir.join("wireless").exists() || dir.join("phy80211").exists();
            out.push(Interface {
                kind: if wifi { "wifi" } else { "ethernet" },
                connected: read_trim(dir.join("carrier")).as_deref() == Some("1")
                    && read_trim(dir.join("operstate")).as_deref() == Some("up"),
                ipv4: ips.get(&name).cloned().unwrap_or_default(),
                name,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub async fn status(&self) -> NetworkStatus {
        let interfaces = self.wired(&ipv4_addresses());
        let mut wifi = WifiStatus::default();
        if let Some((bus, objects)) = self.objects().await {
            if let Some((path, dev, station)) = Self::station(&objects) {
                wifi.available = true;
                wifi.device = prop_str(dev, "Name");
                wifi.powered = prop_bool(dev, "Powered").unwrap_or(false);
                if let Some(st) = station {
                    wifi.state = prop_str(st, "State");
                    wifi.scanning = prop_bool(st, "Scanning").unwrap_or(false);
                    if let Some(net_path) = prop_path(st, "ConnectedNetwork") {
                        wifi.ssid = objects
                            .iter()
                            .find(|(p, _)| p.as_str() == net_path)
                            .and_then(|(_, i)| i.get(I_NETWORK))
                            .and_then(|n| prop_str(n, "Name"));
                        if let Ok(list) = self.ordered(&bus, &path).await {
                            wifi.signal = list.iter().find(|(p, _)| *p == net_path).map(|(_, s)| signal_quality(*s));
                        }
                    }
                }
            }
        }
        NetworkStatus { interfaces, wifi }
    }

    async fn ordered(&self, bus: &Connection, station: &str) -> ApiResult<Vec<(String, i16)>> {
        let reply = bus
            .call_method(Some(IWD), station, Some(I_STATION), "GetOrderedNetworks", &())
            .await
            .map_err(|e| map_iwd_error(e, "listar redes"))?;
        let list: Vec<(OwnedObjectPath, i16)> =
            reply.body().deserialize().map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(list.into_iter().map(|(p, s)| (p.to_string(), s)).collect())
    }

    async fn require_station(&self) -> ApiResult<(Connection, Objects, String)> {
        let (bus, objects) =
            self.objects().await.ok_or_else(|| ApiError::Conflict("no hay Wi-Fi (iwd no está disponible)".into()))?;
        let (path, _, station) = Self::station(&objects)
            .ok_or_else(|| ApiError::Conflict("no se ha encontrado ningún adaptador Wi-Fi".into()))?;
        if station.is_none() {
            return Err(ApiError::Conflict("el Wi-Fi está apagado".into()));
        }
        Ok((bus, objects, path))
    }

    pub async fn networks(&self) -> ApiResult<Vec<WifiNetwork>> {
        let (bus, objects, station) = self.require_station().await?;
        let mut out = Vec::new();
        for (path, strength) in self.ordered(&bus, &station).await? {
            let Some(n) = objects.iter().find(|(p, _)| p.as_str() == path).and_then(|(_, i)| i.get(I_NETWORK)) else {
                continue;
            };
            let Some(ssid) = prop_str(n, "Name") else { continue };
            out.push(WifiNetwork {
                security: prop_str(n, "Type").unwrap_or_else(|| "open".into()),
                signal: signal_quality(strength),
                known: n.contains_key("KnownNetwork"),
                connected: prop_bool(n, "Connected").unwrap_or(false),
                ssid,
            });
        }
        Ok(out)
    }

    pub async fn scan(&self) -> ApiResult<()> {
        let (bus, _, station) = self.require_station().await?;
        match self.call(&bus, &station, I_STATION, "Scan", "buscar redes").await {
            Err(ApiError::Conflict(_)) | Ok(()) => Ok(()), // already scanning is fine
            Err(e) => Err(e),
        }
    }

    pub async fn connect(&self, req: ConnectRequest) -> ApiResult<()> {
        let (bus, objects, station) = self.require_station().await?;
        let ordered = self.ordered(&bus, &station).await?;
        let (path, props) = ordered
            .iter()
            .find_map(|(p, _)| {
                objects
                    .iter()
                    .find(|(op, _)| op.as_str() == p)
                    .and_then(|(_, i)| i.get(I_NETWORK))
                    .filter(|n| prop_str(n, "Name").as_deref() == Some(req.ssid.as_str()))
                    .map(|n| (p.clone(), n))
            })
            .ok_or_else(|| ApiError::NotFound(format!("no se ve la red «{}»", req.ssid)))?;
        let security = prop_str(props, "Type").unwrap_or_default();
        let known = props.contains_key("KnownNetwork");

        match security.as_str() {
            "open" => {}
            "psk" => match req.passphrase.as_deref() {
                Some(pass) => {
                    if !valid_passphrase(pass) {
                        return Err(ApiError::BadRequest(
                            "la contraseña Wi-Fi debe tener entre 8 y 64 caracteres".into(),
                        ));
                    }
                    self.register_agent(&bus).await;
                    self.pending.lock().unwrap().insert(path.clone(), pass.to_string());
                }
                None if known => {}
                None => return Err(ApiError::BadRequest("esta red necesita contraseña".into())),
            },
            other => {
                return Err(ApiError::BadRequest(format!(
                    "seguridad «{other}» no soportada todavía (solo WPA personal)"
                )))
            }
        }

        let call = self.call(&bus, &path, I_NETWORK, "Connect", &format!("conectar a «{}»", req.ssid)).await;
        // The Connect() reply does not always reflect the outcome (e.g. iwd
        // auto-connecting in parallel): trust the network's real state.
        let connected = match &call {
            Err(ApiError::BadRequest(_)) => false,
            _ => self.wait_connected(&path, Duration::from_secs(15)).await,
        };
        self.pending.lock().unwrap().remove(&path);
        if connected {
            tracing::info!("Wi-Fi conectada a «{}»", req.ssid);
            return Ok(());
        }
        tracing::warn!("no se pudo conectar a «{}»: {:?}", req.ssid, call.as_ref().err());
        match call {
            Err(e @ (ApiError::NotFound(_) | ApiError::Conflict(_) | ApiError::Internal(_))) => Err(e),
            _ => Err(ApiError::BadRequest(format!(
                "no se pudo conectar a «{}» (¿contraseña incorrecta o red fuera de alcance?)",
                req.ssid
            ))),
        }
    }

    /// Waits until the network at `path` reports `Connected`, or the timeout.
    async fn wait_connected(&self, path: &str, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some((_, objects)) = self.objects().await {
                let net = objects.iter().find(|(p, _)| p.as_str() == path).and_then(|(_, i)| i.get(I_NETWORK));
                if net.and_then(|n| prop_bool(n, "Connected")) == Some(true) {
                    return true;
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
    }

    pub async fn disconnect(&self) -> ApiResult<()> {
        let (bus, _, station) = self.require_station().await?;
        self.call(&bus, &station, I_STATION, "Disconnect", "desconectar").await
    }

    pub async fn forget(&self, ssid: &str) -> ApiResult<()> {
        let (bus, objects) =
            self.objects().await.ok_or_else(|| ApiError::Conflict("no hay Wi-Fi (iwd no está disponible)".into()))?;
        let path = objects
            .iter()
            .find(|(_, i)| i.get(I_KNOWN).and_then(|k| prop_str(k, "Name")).as_deref() == Some(ssid))
            .map(|(p, _)| p.to_string())
            .ok_or_else(|| ApiError::NotFound(format!("«{ssid}» no es una red guardada")))?;
        self.call(&bus, &path, I_KNOWN, "Forget", "olvidar red").await
    }

    pub async fn set_powered(&self, on: bool) -> ApiResult<()> {
        let (bus, objects) =
            self.objects().await.ok_or_else(|| ApiError::Conflict("no hay Wi-Fi (iwd no está disponible)".into()))?;
        let (path, _, _) = Self::station(&objects)
            .ok_or_else(|| ApiError::Conflict("no se ha encontrado ningún adaptador Wi-Fi".into()))?;
        bus.call_method(
            Some(IWD),
            path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &(I_DEVICE, "Powered", Value::from(on)),
        )
        .await
        .map(|_| ())
        .map_err(|e| map_iwd_error(e, "encender/apagar Wi-Fi"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_and_passphrase() {
        assert_eq!(signal_quality(-5000), 100);
        assert_eq!(signal_quality(-7500), 50);
        assert_eq!(signal_quality(-10500), 0);
        assert!(valid_passphrase("12345678"));
        assert!(!valid_passphrase("1234567"));
        assert!(!valid_passphrase("12345678\nX"));
    }

    #[test]
    fn wired_interfaces_from_sysfs() {
        let root = std::env::temp_dir().join(format!("makid-net-{}", uuid::Uuid::new_v4()));
        for (name, physical, wifi, carrier) in
            [("eth0", true, false, "1"), ("wlan0", true, true, "0"), ("virbr0", false, false, "1")]
        {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            if physical {
                std::fs::create_dir_all(d.join("device")).unwrap();
            }
            if wifi {
                std::fs::create_dir_all(d.join("wireless")).unwrap();
            }
            std::fs::write(d.join("carrier"), carrier).unwrap();
            std::fs::write(d.join("operstate"), if carrier == "1" { "up" } else { "down" }).unwrap();
        }
        let net = Network { sys_net: root.clone(), bus: Mutex::new(None), pending: Pending::default() };
        let list = net.wired(&HashMap::from([("eth0".to_string(), vec!["10.0.0.2".to_string()])]));
        assert_eq!(list.len(), 2, "virtual interfaces are skipped");
        assert_eq!((list[0].name.as_str(), list[0].kind, list[0].connected), ("eth0", "ethernet", true));
        assert_eq!(list[0].ipv4, vec!["10.0.0.2"]);
        assert_eq!((list[1].name.as_str(), list[1].kind, list[1].connected), ("wlan0", "wifi", false));
        let _ = std::fs::remove_dir_all(root);
    }
}
