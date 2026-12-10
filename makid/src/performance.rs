// SPDX-License-Identifier: GPL-3.0-or-later
//! Performance mode: one VM takes the whole machine.
//!
//! Starting a VM whose policy has `performance` on:
//! 1. validates the chosen GPUs (IOMMU, not owned by another VM),
//! 2. **saves every other VM to disk** (they would not fit anyway),
//! 3. backs up the VM's normal definition and redefines it with one vCPU per
//!    host CPU (single-socket topology, so Windows uses them all), almost all
//!    the host RAM, the chosen GPUs (+ their sibling functions) and, when it
//!    has a GPU, the host keyboard/mouse via evdev (both Ctrl keys switch them
//!    between the VM and MakiOS),
//! 4. starts it.
//!
//! When the VM stops, its normal definition is restored and the saved VMs are
//! resumed. The record is persisted, so this also works across makid restarts.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::devices::{Devices, HostDev};
use crate::error::{ApiError, ApiResult};
use crate::libvirt::{Action, Libvirt, VmState};
use crate::xml;

const MIB: u64 = 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerfRecord {
    pub uuid: String,
    pub name: String,
    /// VMs saved to disk to make room; resumed afterwards.
    pub displaced: Vec<String>,
    pub vcpus: u32,
    pub memory_mib: u64,
    pub gpus: Vec<String>,
    /// Every host GPU went to the VM: MakiOS has no display meanwhile.
    pub host_without_gpu: bool,
}

/// What the performance definition needs from the host.
#[derive(Debug, Clone)]
pub struct PerfSizing {
    pub vcpus: u32,
    pub threads_per_core: u32,
    pub memory_kib: u64,
    pub hostdevs: Vec<HostDev>,
    /// (evdev path, is keyboard)
    pub inputs: Vec<(String, bool)>,
}

pub struct Performance {
    record_path: PathBuf,
    backup_dir: PathBuf,
    record: Mutex<Option<PerfRecord>>,
}

/// Fixed memory QEMU itself needs next to the guest RAM.
const QEMU_FIXED_KIB: u64 = 160 * MIB;
/// Safety margin left free on the host.
const HOST_MARGIN_KIB: u64 = 256 * MIB;

/// Guest RAM for the performance VM out of the memory that is free once the
/// machine has been cleared: everything except what QEMU needs (fixed part
/// plus ~1/64 of the guest for page tables and device memory) and a margin.
/// Never less than the VM normally has.
pub fn perf_memory_kib(available_kib: u64, normal_kib: u64) -> u64 {
    let usable = available_kib.saturating_sub(QEMU_FIXED_KIB + HOST_MARGIN_KIB);
    let guest = usable * 64 / 65;
    (guest / MIB * MIB).max(normal_kib)
}

// ---- desktop session (Desktop Manager) ------------------------------------

/// Environment file read by the desktop session (`desktop-session`).
const DESKTOP_ENV: &str = "/run/makios/desktop.env";

fn desktop_managed() -> bool {
    Path::new("/etc/init.d/makios-desktop").exists()
}

fn desktop(action: &str) {
    if !desktop_managed() {
        return;
    }
    match std::process::Command::new("rc-service").args(["makios-desktop", action]).status() {
        Ok(st) if st.success() => tracing::info!("escritorio: {action}"),
        other => tracing::warn!("escritorio: no se pudo hacer {action}: {other:?}"),
    }
}

/// DRM card nodes (`/dev/dri/cardN`) of the given PCI devices.
fn drm_cards(addresses: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for a in addresses {
        if let Ok(d) = std::fs::read_dir(format!("/sys/bus/pci/devices/{a}/drm")) {
            for e in d.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with("card") {
                    out.push(format!("/dev/dri/{n}"));
                }
            }
        }
    }
    out
}

/// Restricts the desktop to the GPUs the host keeps (None = no restriction).
fn desktop_gpus(keep: Option<&[String]>) {
    if !desktop_managed() {
        return;
    }
    let res = match keep {
        Some(gpus) => std::fs::create_dir_all("/run/makios")
            .and_then(|_| std::fs::write(DESKTOP_ENV, format!("WLR_DRM_DEVICES={}\n", drm_cards(gpus).join(":")))),
        None => match std::fs::remove_file(DESKTOP_ENV) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    };
    if let Err(e) = res {
        tracing::warn!("no se pudo configurar las GPUs del escritorio: {e}");
    }
}

// ---- XML editing ----------------------------------------------------------

/// Byte range of the first `<tag ...>...</tag>` or `<tag .../>` element.
fn element_range(doc: &str, tag: &str) -> Option<(usize, usize)> {
    let open = format!("<{tag}");
    let mut from = 0;
    while let Some(pos) = doc[from..].find(&open) {
        let start = from + pos;
        let after = doc[start + open.len()..].chars().next()?;
        if after.is_whitespace() || after == '>' || after == '/' {
            let gt = start + doc[start..].find('>')?;
            if doc[..gt].ends_with('/') {
                return Some((start, gt + 1));
            }
            let close = format!("</{tag}>");
            let end = gt + doc[gt..].find(&close)? + close.len();
            return Some((start, end));
        }
        from = start + open.len();
    }
    None
}

fn replace_element(doc: &mut String, tag: &str, new: &str) -> bool {
    match element_range(doc, tag) {
        Some((a, b)) => {
            doc.replace_range(a..b, new);
            true
        }
        None => false,
    }
}

fn insert_after(doc: &mut String, anchor: &str, new: &str) -> bool {
    match doc.find(anchor) {
        Some(p) => {
            doc.insert_str(p + anchor.len(), new);
            true
        }
        None => false,
    }
}

/// Turns a VM's normal (inactive) definition into its performance definition.
pub fn build_perf_xml(normal: &str, s: &PerfSizing) -> ApiResult<String> {
    let bad = |what: &str| ApiError::Internal(format!("definición de la VM inesperada: falta {what}"));
    let mut doc = normal.to_string();

    // CPUs: one vCPU per host CPU, live pinning is done by the engine.
    if !replace_element(&mut doc, "vcpu", &format!("<vcpu placement='static'>{}</vcpu>", s.vcpus)) {
        return Err(bad("<vcpu>"));
    }
    while let Some((a, b)) = element_range(&doc, "vcpus") {
        doc.replace_range(a..b, "");
    }
    while let Some((a, b)) = element_range(&doc, "cputune") {
        doc.replace_range(a..b, "");
    }

    // Single socket with the host's cores/threads layout.
    let threads = s.threads_per_core.max(1);
    let threads = if s.vcpus % threads == 0 { threads } else { 1 };
    let topology =
        format!("<topology sockets='1' dies='1' clusters='1' cores='{}' threads='{threads}'/>", s.vcpus / threads);
    let passthrough = element_range(&doc, "cpu").is_some_and(|(a, b)| doc[a..b].contains("host-passthrough"));
    while let Some((a, b)) = element_range(&doc, "cpu") {
        doc.replace_range(a..b, "");
    }
    let cpu = if passthrough {
        format!("<cpu mode='host-passthrough' check='none' migratable='on'>{topology}</cpu>")
    } else {
        format!("<cpu>{topology}</cpu>")
    };
    if !insert_after(&mut doc, "</features>", &cpu) && !insert_after(&mut doc, "</os>", &cpu) {
        return Err(bad("</os>"));
    }

    // Memory: fixed at the performance size.
    let kib = s.memory_kib;
    if !replace_element(&mut doc, "memory", &format!("<memory unit='KiB'>{kib}</memory>")) {
        return Err(bad("<memory>"));
    }
    if !replace_element(&mut doc, "currentMemory", &format!("<currentMemory unit='KiB'>{kib}</currentMemory>")) {
        insert_after(
            &mut doc,
            &format!("<memory unit='KiB'>{kib}</memory>"),
            &format!("<currentMemory unit='KiB'>{kib}</currentMemory>"),
        );
    }

    // Devices: GPUs and, with them, the host keyboard and mouse.
    let existing = xml::parse_domain(&doc).map(|i| i.hostdevs).unwrap_or_default();
    let mut extra = String::new();
    for h in s.hostdevs.iter().filter(|h| !existing.contains(h)) {
        extra.push_str(&h.to_xml().ok_or_else(|| ApiError::BadRequest(format!("dispositivo no válido: {h:?}")))?);
    }
    for (path, keyboard) in &s.inputs {
        let path = xml::escape(path);
        extra.push_str(&if *keyboard {
            format!("<input type='evdev'><source dev='{path}' grab='all' grabToggle='ctrl-ctrl' repeat='on'/></input>")
        } else {
            format!("<input type='evdev'><source dev='{path}'/></input>")
        });
    }
    match doc.rfind("</devices>") {
        Some(p) => doc.insert_str(p, &extra),
        None => return Err(bad("</devices>")),
    }

    roxmltree::Document::parse(&doc).map_err(|e| ApiError::Internal(format!("XML de rendimiento no válido: {e}")))?;
    Ok(doc)
}

/// Keyboards and mice to hand to a VM that has its own GPU.
fn evdev_inputs() -> Vec<(String, bool)> {
    let dir = std::env::var("MAKID_INPUT_BY_ID").unwrap_or_else(|_| "/dev/input/by-id".into());
    let mut out: Vec<(String, bool)> = std::fs::read_dir(&dir)
        .map(|d| {
            d.flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let path = Path::new(&dir).join(&name).to_string_lossy().into_owned();
                    if name.ends_with("-event-kbd") {
                        Some((path, true))
                    } else if name.ends_with("-event-mouse") {
                        Some((path, false))
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    // Only one device may own the grab toggle: the first keyboard.
    let mut seen_kbd = false;
    for (_, kbd) in out.iter_mut() {
        if *kbd && seen_kbd {
            *kbd = false;
        }
        seen_kbd |= *kbd;
    }
    out
}

fn host_cpu_layout() -> (u32, u32) {
    let cpus = std::fs::read_to_string("/sys/devices/system/cpu/online")
        .map(|s| crate::resources::parse_cpu_list(&s).len() as u32)
        .unwrap_or(0)
        .max(1);
    let threads = std::fs::read_to_string("/sys/devices/system/cpu/cpu0/topology/thread_siblings_list")
        .map(|s| crate::resources::parse_cpu_list(&s).len() as u32)
        .unwrap_or(1)
        .max(1);
    (cpus, threads)
}

impl Performance {
    pub fn load(state_dir: &Path) -> Self {
        let record_path = state_dir.join("performance.json");
        let record = std::fs::read(&record_path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        Self { backup_dir: state_dir.join("perf-backup"), record_path, record: Mutex::new(record) }
    }

    fn backup_path(&self, uuid: &str) -> PathBuf {
        self.backup_dir.join(format!("{uuid}.xml"))
    }

    fn persist(&self, rec: &Option<PerfRecord>) {
        let res = match rec {
            Some(r) => std::fs::create_dir_all(self.record_path.parent().unwrap_or(Path::new("/")))
                .and_then(|_| std::fs::write(&self.record_path, serde_json::to_vec_pretty(r).unwrap_or_default())),
            None => match std::fs::remove_file(&self.record_path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        };
        if let Err(e) = res {
            tracing::warn!("no se pudo guardar el estado del modo rendimiento: {e}");
        }
    }

    pub fn active(&self) -> Option<PerfRecord> {
        self.record.lock().unwrap().clone()
    }

    /// Refuses to start another VM while one is in performance mode.
    pub fn guard(&self, uuid: &str) -> ApiResult<()> {
        match self.active() {
            Some(r) if r.uuid != uuid => Err(ApiError::Conflict(format!(
                "«{}» está en modo rendimiento y ocupa todo el equipo: apágala antes de usar otra máquina virtual",
                r.name
            ))),
            _ => Ok(()),
        }
    }

    /// Starts `uuid` in performance mode (see module docs).
    pub fn start(&self, lv: &Libvirt, devices: &Devices, uuid: &str) -> ApiResult<()> {
        self.finish_if_stopped(lv); // clear a stale record first
        let mut rec = self.record.lock().unwrap();
        if let Some(r) = rec.as_ref() {
            return Err(ApiError::Conflict(format!("«{}» ya está en modo rendimiento", r.name)));
        }
        let policy = lv.policy(uuid)?;
        let vm = lv.vm(uuid)?.summary;
        if !matches!(vm.state, VmState::Shutoff | VmState::Crashed) {
            return Err(ApiError::Conflict(
                "apaga la VM para arrancarla en modo rendimiento (necesita reconfigurarse)".into(),
            ));
        }

        // ---- GPUs ---------------------------------------------------------
        let assigned = lv.assigned_devices()?;
        let pci = devices.pci(&assigned);
        let mut hostdevs = Vec::new();
        if !policy.perf_gpus.is_empty() && !devices.iommu_enabled() {
            return Err(ApiError::Conflict(
                "el IOMMU está desactivado: no se puede dar una GPU a la VM (actívalo en la BIOS/UEFI)".into(),
            ));
        }
        for g in &policy.perf_gpus {
            let d = pci
                .iter()
                .find(|d| &d.address == g && d.kind == "gpu")
                .ok_or_else(|| ApiError::NotFound(format!("no se encuentra la GPU {g}")))?;
            if let Some(owner) = d.assigned_to.as_ref().filter(|o| **o != vm.name) {
                return Err(ApiError::Conflict(format!("la GPU {g} está asignada a «{owner}»")));
            }
            hostdevs.push(HostDev::Pci { address: g.clone() });
            let slot = &g[..g.len() - 1];
            for m in d.group_members.iter().filter(|m| m.starts_with(slot)) {
                hostdevs.push(HostDev::Pci { address: m.clone() });
            }
        }
        let kept_gpus: Vec<String> = pci
            .iter()
            .filter(|d| d.kind == "gpu" && !policy.perf_gpus.contains(&d.address))
            .map(|d| d.address.clone())
            .collect();
        let host_without_gpu = !policy.perf_gpus.is_empty() && kept_gpus.is_empty();

        // ---- make room: save every other VM -------------------------------
        let mut displaced = Vec::new();
        for other in lv.list_vms()? {
            if other.uuid == uuid || !matches!(other.state, VmState::Running | VmState::Paused | VmState::Stopping) {
                continue;
            }
            if let Err(e) = lv.action(&other.uuid, Action::Save) {
                Self::resume_all(lv, &displaced);
                return Err(ApiError::Conflict(format!("no se pudo guardar «{}»: {e}", other.name)));
            }
            tracing::info!("modo rendimiento: «{}» guardada en disco", other.name);
            displaced.push(other.uuid);
        }

        // ---- free the GPUs: the compositor opens every card ----------------
        // (it would keep the VM's GPU busy). It comes back after the VM starts,
        // limited to the GPUs the host keeps, or stays off if there are none.
        let with_gpu = !hostdevs.is_empty();
        if with_gpu {
            desktop("stop");
        }

        // ---- performance definition --------------------------------------
        let (cpus, threads) = host_cpu_layout();
        let available = crate::host::read_memory().map(|(_, a)| a).unwrap_or(vm.memory_mib * MIB);
        let sizing = PerfSizing {
            vcpus: cpus,
            threads_per_core: threads,
            memory_kib: perf_memory_kib(available, vm.memory_mib * MIB),
            inputs: if hostdevs.is_empty() { Vec::new() } else { evdev_inputs() },
            hostdevs,
        };
        let normal = lv.inactive_xml(uuid)?;
        let undo = |msg: String| {
            if with_gpu {
                desktop("start");
            }
            Self::resume_all(lv, &displaced);
            ApiError::Internal(msg)
        };
        let perf_xml = build_perf_xml(&normal, &sizing).map_err(|e| undo(e.to_string()))?;
        std::fs::create_dir_all(&self.backup_dir)
            .and_then(|_| std::fs::write(self.backup_path(uuid), &normal))
            .map_err(|e| undo(format!("no se pudo guardar la copia de la configuración: {e}")))?;
        lv.define_xml(&perf_xml).map_err(|e| undo(e.to_string()))?;

        *rec = Some(PerfRecord {
            uuid: uuid.to_string(),
            name: vm.name.clone(),
            displaced: displaced.clone(),
            vcpus: sizing.vcpus,
            memory_mib: sizing.memory_kib / MIB,
            gpus: policy.perf_gpus.clone(),
            host_without_gpu,
        });
        self.persist(&rec);

        if let Err(e) = lv.action(uuid, Action::Start) {
            let _ = lv.define_xml(&normal);
            let _ = std::fs::remove_file(self.backup_path(uuid));
            if with_gpu {
                desktop("start");
            }
            Self::resume_all(lv, &displaced);
            *rec = None;
            self.persist(&rec);
            return Err(e);
        }
        if with_gpu && !host_without_gpu {
            desktop_gpus(Some(&kept_gpus));
            desktop("start");
        }
        tracing::info!(
            "«{}» en modo rendimiento: {} vCPU, {} MiB, GPUs {:?}{}",
            vm.name,
            sizing.vcpus,
            sizing.memory_kib / MIB,
            policy.perf_gpus,
            if host_without_gpu { " (MakiOS queda sin GPU)" } else { "" }
        );
        Ok(())
    }

    fn resume_all(lv: &Libvirt, uuids: &[String]) {
        for u in uuids {
            if let Err(e) = lv.action(u, Action::Start) {
                tracing::warn!("no se pudo restaurar {u}: {e}");
            }
        }
    }

    /// Called by the engine every tick. While the performance VM runs it
    /// returns its UUID; once it has stopped, restores its normal definition
    /// and the saved VMs, and returns None.
    pub fn finish_if_stopped(&self, lv: &Libvirt) -> Option<String> {
        let mut rec = self.record.lock().unwrap();
        let r = rec.clone()?;
        let state = lv.vm(&r.uuid).map(|v| v.summary.state);
        if let Ok(VmState::Running | VmState::Paused | VmState::Stopping) = state {
            return Some(r.uuid);
        }
        if let Ok(normal) = std::fs::read_to_string(self.backup_path(&r.uuid)) {
            if state.is_ok() {
                if let Err(e) = lv.define_xml(&normal) {
                    tracing::warn!("no se pudo restaurar la configuración de «{}»: {e}", r.name);
                    return None; // keep the record and retry next tick
                }
            }
            let _ = std::fs::remove_file(self.backup_path(&r.uuid));
        }
        if !r.gpus.is_empty() {
            // The GPUs are back with the host: restart the desktop on all of them.
            desktop("stop");
            desktop_gpus(None);
            desktop("start");
        }
        Self::resume_all(lv, &r.displaced);
        tracing::info!("modo rendimiento de «{}» terminado; {} VM(s) restauradas", r.name, r.displaced.len());
        *rec = None;
        self.persist(&rec);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::{render_domain, DomainSpec, NetworkMode, OsFamily};

    fn normal_xml() -> String {
        render_domain(&DomainSpec {
            name: "juegos".into(),
            uuid: "6f1c1c6e-0000-4000-8000-000000000000".into(),
            os: OsFamily::Windows,
            vcpus: 4,
            memory_mib: 8192,
            disk_path: "/var/lib/libvirt/images/juegos.qcow2".into(),
            iso_path: None,
            network: NetworkMode::User,
            domain_type: "kvm",
            uefi: true,
            secure_boot: true,
            tpm: true,
        })
    }

    #[test]
    fn performance_definition() {
        let sizing = PerfSizing {
            vcpus: 12,
            threads_per_core: 2,
            memory_kib: 28 * 1024 * MIB,
            hostdevs: vec![
                HostDev::Pci { address: "0000:01:00.0".into() },
                HostDev::Pci { address: "0000:01:00.1".into() },
            ],
            inputs: vec![
                ("/dev/input/by-id/kbd-event-kbd".into(), true),
                ("/dev/input/by-id/m-event-mouse".into(), false),
            ],
        };
        let x = build_perf_xml(&normal_xml(), &sizing).unwrap();
        assert!(x.contains("<vcpu placement='static'>12</vcpu>"));
        assert!(x.contains("<topology sockets='1' dies='1' clusters='1' cores='6' threads='2'/>"));
        assert!(x.contains("mode='host-passthrough'"));
        assert_eq!(x.matches("<cpu").count(), 1, "the old <cpu> element is replaced");
        assert!(x.contains(&format!("<memory unit='KiB'>{}</memory>", 28 * 1024 * MIB)));
        assert!(x.contains(&format!("<currentMemory unit='KiB'>{}</currentMemory>", 28 * 1024 * MIB)));
        assert!(x.contains("grabToggle='ctrl-ctrl'"));
        let info = crate::xml::parse_domain(&x).unwrap();
        assert_eq!(info.hostdevs, sizing.hostdevs);
        assert_eq!(info.disks.len(), 1, "everything else is kept");
        // Applying it twice does not duplicate devices.
        let again = build_perf_xml(&x, &sizing).unwrap();
        assert_eq!(crate::xml::parse_domain(&again).unwrap().hostdevs.len(), 2);
    }

    #[test]
    fn odd_core_counts_fall_back_to_one_thread() {
        let sizing =
            PerfSizing { vcpus: 5, threads_per_core: 2, memory_kib: 4096 * MIB, hostdevs: vec![], inputs: vec![] };
        let x = build_perf_xml(&normal_xml(), &sizing).unwrap();
        assert!(x.contains("cores='5' threads='1'"));
        assert!(!x.contains("<input type='evdev'"), "no GPU: keyboard and mouse stay with MakiOS");
    }

    #[test]
    fn memory_sizing() {
        let g = 1024 * MIB;
        // 15 GiB free on a 16 GiB machine → ≈14.4 GiB for the guest.
        assert_eq!(perf_memory_kib(15 * g, 2 * g) / MIB, 14714);
        // Never less than the VM normally has.
        assert_eq!(perf_memory_kib(2 * g, 4 * g), 4 * g);
    }

    #[test]
    fn element_ranges() {
        let d = "<a><cputune><x/></cputune><cpu mode='x'/><cpus/></a>";
        assert_eq!(&d[element_range(d, "cpu").unwrap().0..element_range(d, "cpu").unwrap().1], "<cpu mode='x'/>");
        assert_eq!(
            &d[element_range(d, "cputune").unwrap().0..element_range(d, "cputune").unwrap().1],
            "<cputune><x/></cputune>"
        );
        assert!(element_range(d, "vcpu").is_none());
    }
}
