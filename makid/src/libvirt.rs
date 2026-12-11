// SPDX-License-Identifier: GPL-3.0-or-later
//! libvirt integration: the only module that talks to libvirt.
//!
//! All functions here are blocking; call them through `tokio::task::spawn_blocking`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use virt::connect::Connect;
use virt::domain::{Domain, DomainState};
use virt::storage_pool::StoragePool;
use virt::storage_vol::StorageVol;
use virt::sys;

use crate::config::Config;
use crate::devices::{Devices, HostDev};
use crate::error::{ApiError, ApiResult};
use crate::resources::{cpumap, Desired, MemInfo, ResourcePolicy, VmInput, RES_KEY, RES_NS};
use crate::xml::{self, DiskInfo, DomainSpec, GraphicsInfo, NetworkMode, OsFamily};

/// Information about the virtualization host.
#[derive(Debug, Serialize)]
pub struct HostInfo {
    pub hostname: String,
    pub uri: String,
    pub libvirt_version: String,
    pub cpu_model: String,
    pub cpus: u32,
    pub mhz: u32,
    pub memory_kib: u64,
    /// Whether hardware acceleration (KVM) is available to libvirt.
    pub kvm: bool,
}

/// VM run state as exposed by the API.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VmState {
    Running,
    Paused,
    Stopping,
    Shutoff,
    Crashed,
    Suspended,
    Unknown,
}

impl VmState {
    fn from_libvirt(s: virt::domain::DomainStateEnum) -> Self {
        match s.unwrap_or(DomainState::NoState) {
            DomainState::Running | DomainState::Blocked => Self::Running,
            DomainState::Paused => Self::Paused,
            DomainState::Shutdown => Self::Stopping,
            DomainState::Shutoff => Self::Shutoff,
            DomainState::Crashed => Self::Crashed,
            DomainState::PMSuspended => Self::Suspended,
            DomainState::NoState => Self::Unknown,
        }
    }
}

/// VM summary used by listings.
#[derive(Debug, Serialize)]
pub struct VmSummary {
    pub uuid: String,
    pub name: String,
    pub state: VmState,
    pub os: OsFamily,
    pub vcpus: u32,
    /// Configured (maximum) memory.
    pub memory_mib: u64,
    /// Memory currently assigned (balloon), when running.
    pub current_memory_mib: u64,
    /// Guest CPU usage normalised to its vCPUs, in percent.
    pub cpu_usage: f64,
    pub autostart: bool,
    pub persistent: bool,
    /// Memory state saved to disk ("suspended to disk"); restored on next start.
    pub saved: bool,
    /// Resource profile and performance mode (Level 3).
    pub resources: ResourcePolicy,
}

/// Full VM description.
#[derive(Debug, Serialize)]
pub struct VmDetail {
    #[serde(flatten)]
    pub summary: VmSummary,
    pub disks: Vec<DiskInfo>,
    pub graphics: Option<GraphicsInfo>,
    pub hostdevs: Vec<HostDev>,
}

/// Request to create a VM.
#[derive(Debug, Deserialize)]
pub struct CreateVm {
    pub name: String,
    #[serde(default)]
    pub os: OsFamily,
    pub vcpus: u32,
    pub memory_mib: u64,
    pub disk_gib: u64,
    #[serde(default)]
    pub iso_path: Option<String>,
    #[serde(default)]
    pub start: bool,
    /// UEFI firmware (default: only for Windows).
    #[serde(default)]
    pub uefi: Option<bool>,
    /// Emulated TPM 2.0 (default: only for Windows; needed by Windows 11).
    #[serde(default)]
    pub tpm: Option<bool>,
}

/// Request to change VM resources (applied to the persistent config).
#[derive(Debug, Deserialize)]
pub struct UpdateResources {
    pub vcpus: Option<u32>,
    pub memory_mib: Option<u64>,
}

/// Lifecycle actions.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Start,
    Shutdown,
    /// Forced power-off.
    Destroy,
    Reboot,
    Reset,
    Pause,
    Resume,
    /// Save memory to disk and stop ("suspend to disk"); `Start` restores it.
    Save,
}

/// Installation medium found on the host.
#[derive(Debug, Serialize)]
pub struct Media {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
}

/// Shared libvirt service.
pub struct Libvirt {
    cfg: Config,
    conn: Mutex<Option<Connect>>,
    /// Last (cpu_time ns, sample instant) per VM, for usage computation.
    cpu_samples: Mutex<HashMap<String, (u64, Instant)>>,
}

const KIB_PER_MIB: u64 = 1024;
pub const MAX_VCPUS: u32 = 256;

fn validate_name(name: &str) -> ApiResult<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.starts_with('.');
    if ok {
        Ok(())
    } else {
        Err(ApiError::BadRequest("el nombre debe tener 1-64 caracteres: letras, números, '-', '_' o '.'".into()))
    }
}

impl Libvirt {
    pub fn new(cfg: Config) -> Self {
        Self { cfg, conn: Mutex::new(None), cpu_samples: Mutex::new(HashMap::new()) }
    }

    /// Returns a live connection, reconnecting if libvirtd went away.
    fn conn(&self) -> ApiResult<Connect> {
        let mut guard = self.conn.lock().unwrap();
        if let Some(c) = guard.as_ref() {
            if c.is_alive().unwrap_or(false) {
                return Ok(c.clone());
            }
        }
        let c = Connect::open(Some(&self.cfg.libvirt_uri)).map_err(|e| {
            ApiError::Libvirt(format!("no se pudo conectar a {}: {}", self.cfg.libvirt_uri, e.message()))
        })?;
        *guard = Some(c.clone());
        Ok(c)
    }

    fn domain(&self, conn: &Connect, uuid: &str) -> ApiResult<Domain> {
        uuid::Uuid::parse_str(uuid).map_err(|_| ApiError::BadRequest("UUID no válido".into()))?;
        Ok(conn.lookup_domain_by_uuid_string(uuid)?)
    }

    fn caps_have(conn: &Connect, kind: &str) -> bool {
        conn.capabilities()
            .map(|caps| caps.contains(&format!("type='{kind}'")) || caps.contains(&format!("type=\"{kind}\"")))
            .unwrap_or(false)
    }

    fn kvm_available(conn: &Connect) -> bool {
        Self::caps_have(conn, "kvm")
    }

    /// Best domain type offered by the hypervisor (`test` only with the mock driver).
    fn domain_type(conn: &Connect) -> &'static str {
        if Self::kvm_available(conn) {
            "kvm"
        } else if Self::caps_have(conn, "test") && !Self::caps_have(conn, "qemu") {
            "test"
        } else {
            "qemu"
        }
    }

    pub fn host_info(&self) -> ApiResult<HostInfo> {
        let conn = self.conn()?;
        let node = conn.node_info()?;
        let v = conn.lib_version()?;
        Ok(HostInfo {
            hostname: conn.hostname()?,
            uri: conn.uri()?,
            libvirt_version: format!("{}.{}.{}", v / 1_000_000, (v / 1000) % 1000, v % 1000),
            cpu_model: node.model,
            cpus: node.cpus,
            mhz: node.mhz,
            memory_kib: node.memory,
            kvm: Self::kvm_available(&conn),
        })
    }

    fn summarize(&self, dom: &Domain) -> ApiResult<(VmSummary, xml::DomainXmlInfo)> {
        let uuid = dom.uuid_string()?;
        let info = dom.info()?;
        let state = VmState::from_libvirt(info.state);
        let xml_info = xml::parse_domain(&dom.xml_desc(0)?)
            .map_err(|e| ApiError::Internal(format!("XML del dominio no válido: {e}")))?;

        let cpu_usage = {
            let mut samples = self.cpu_samples.lock().unwrap();
            let now = Instant::now();
            let usage = match samples.get(&uuid) {
                Some(&(prev, at)) if state == VmState::Running && info.cpu_time >= prev => {
                    let elapsed_ns = now.duration_since(at).as_nanos() as f64;
                    if elapsed_ns > 0.0 {
                        (info.cpu_time - prev) as f64 * 100.0 / (elapsed_ns * info.nr_virt_cpu.max(1) as f64)
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            samples.insert(uuid.clone(), (info.cpu_time, now));
            usage.clamp(0.0, 100.0)
        };

        let summary = VmSummary {
            uuid,
            name: dom.name()?,
            state,
            os: xml_info.os,
            vcpus: info.nr_virt_cpu,
            memory_mib: info.max_mem / KIB_PER_MIB,
            current_memory_mib: if state == VmState::Shutoff { 0 } else { info.memory / KIB_PER_MIB },
            cpu_usage,
            autostart: dom.autostart().unwrap_or(false),
            persistent: dom.is_persistent().unwrap_or(false),
            saved: dom.has_managed_save(0).unwrap_or(false),
            resources: Self::read_policy(dom, sys::VIR_DOMAIN_AFFECT_CONFIG),
        };
        Ok((summary, xml_info))
    }

    pub fn list_vms(&self) -> ApiResult<Vec<VmSummary>> {
        let conn = self.conn()?;
        let mut out = Vec::new();
        for dom in conn.list_all_domains(0)? {
            match self.summarize(&dom) {
                Ok((s, _)) => out.push(s),
                // A domain may vanish between listing and inspection.
                Err(ApiError::NotFound(_)) => {}
                Err(e) => return Err(e),
            }
        }
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(out)
    }

    pub fn vm(&self, uuid: &str) -> ApiResult<VmDetail> {
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        let (summary, x) = self.summarize(&dom)?;
        Ok(VmDetail { summary, disks: x.disks, graphics: x.graphics, hostdevs: x.hostdevs })
    }

    /// Ensures the configured storage pool exists and is active.
    fn ensure_pool(&self, conn: &Connect) -> ApiResult<StoragePool> {
        let pool = match conn.lookup_storage_pool_by_name(&self.cfg.storage_pool) {
            Ok(p) => p,
            Err(_) => {
                tracing::info!("creando pool de almacenamiento '{}'", self.cfg.storage_pool);
                let pool_xml = format!(
                    "<pool type='dir'><name>{}</name><target><path>{}</path></target></pool>",
                    xml::escape(&self.cfg.storage_pool),
                    xml::escape(&self.cfg.storage_path.to_string_lossy())
                );
                let p = conn.define_storage_pool_xml(&pool_xml, 0)?;
                p.build(0)?;
                let _ = p.set_autostart(true);
                p
            }
        };
        if !pool.is_active()? {
            pool.create(0)?;
        }
        Ok(pool)
    }

    /// Picks the libvirt `default` network if usable, else user-mode networking.
    fn pick_network(conn: &Connect) -> NetworkMode {
        match conn.lookup_network_by_name("default") {
            Ok(net) => {
                if net.is_active().unwrap_or(false) || net.create().is_ok() {
                    NetworkMode::Libvirt("default".into())
                } else {
                    tracing::warn!("la red 'default' no se pudo activar; usando red de usuario");
                    NetworkMode::User
                }
            }
            Err(_) => NetworkMode::User,
        }
    }

    pub fn create_vm(&self, req: CreateVm) -> ApiResult<VmDetail> {
        validate_name(&req.name)?;
        if req.vcpus == 0 || req.vcpus > MAX_VCPUS {
            return Err(ApiError::BadRequest(format!("vCPU debe estar entre 1 y {MAX_VCPUS}")));
        }
        if req.memory_mib < 128 {
            return Err(ApiError::BadRequest("la memoria mínima es 128 MiB".into()));
        }
        if req.disk_gib == 0 || req.disk_gib > 16 * 1024 {
            return Err(ApiError::BadRequest("el disco debe estar entre 1 GiB y 16 TiB".into()));
        }
        if let Some(iso) = &req.iso_path {
            if !Path::new(iso).is_file() {
                return Err(ApiError::BadRequest(format!("no existe la imagen {iso}")));
            }
        }

        let conn = self.conn()?;
        if conn.lookup_domain_by_name(&req.name).is_ok() {
            return Err(ApiError::Conflict(format!("ya existe una VM llamada '{}'", req.name)));
        }
        let node = conn.node_info()?;
        if req.memory_mib * KIB_PER_MIB > node.memory {
            return Err(ApiError::BadRequest("la memoria pedida supera la del anfitrión".into()));
        }

        let pool = self.ensure_pool(&conn)?;
        let vol_xml = format!(
            "<volume><name>{}.qcow2</name><capacity unit='GiB'>{}</capacity>\
             <target><format type='qcow2'/></target></volume>",
            xml::escape(&req.name),
            req.disk_gib
        );
        let vol = StorageVol::create_xml(&pool, &vol_xml, 0)?;
        let disk_path = vol.path()?;

        let windows = req.os == OsFamily::Windows;
        let uefi = req.uefi.unwrap_or(windows);
        let spec = DomainSpec {
            name: req.name.clone(),
            uuid: uuid::Uuid::new_v4().to_string(),
            os: req.os,
            vcpus: req.vcpus,
            memory_mib: req.memory_mib,
            disk_path,
            iso_path: req.iso_path.clone(),
            network: Self::pick_network(&conn),
            domain_type: Self::domain_type(&conn),
            uefi,
            secure_boot: uefi && windows,
            tpm: req.tpm.unwrap_or(windows),
        };
        let dom = match conn.define_domain_xml(&xml::render_domain(&spec)) {
            Ok(d) => d,
            Err(e) => {
                let _ = vol.delete(0);
                return Err(e.into());
            }
        };
        tracing::info!("VM '{}' creada ({})", spec.name, spec.uuid);
        if req.start {
            dom.create()?;
        }
        self.vm(&spec.uuid)
    }

    pub fn action(&self, uuid: &str, action: Action) -> ApiResult<()> {
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        match action {
            Action::Start => {
                dom.create()?;
            }
            Action::Shutdown => dom.shutdown()?,
            Action::Destroy => dom.destroy()?,
            Action::Reboot => dom.reboot(sys::VIR_DOMAIN_REBOOT_DEFAULT as _)?,
            Action::Reset => dom.reset()?,
            Action::Pause => dom.suspend()?,
            Action::Resume => dom.resume()?,
            Action::Save => {
                if crate::stealth::blocks_save(&dom.xml_desc(0)?) {
                    return Err(ApiError::Conflict(
                        "una VM en modo rendimiento no se puede guardar en disco: apágala o déjala en marcha".into(),
                    ));
                }
                dom.managed_save(0)?
            }
        }
        tracing::info!("acción {action:?} sobre {uuid}");
        Ok(())
    }

    pub fn update_resources(&self, uuid: &str, req: UpdateResources) -> ApiResult<VmDetail> {
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        if dom.is_active()? {
            return Err(ApiError::Conflict(
                "apaga la VM antes de cambiar sus recursos (el ajuste en caliente llegará con el perfil dinámico)"
                    .into(),
            ));
        }
        if let Some(v) = req.vcpus {
            if v == 0 || v > MAX_VCPUS {
                return Err(ApiError::BadRequest(format!("vCPU debe estar entre 1 y {MAX_VCPUS}")));
            }
            let cfg = sys::VIR_DOMAIN_VCPU_CONFIG;
            let max = sys::VIR_DOMAIN_VCPU_CONFIG | sys::VIR_DOMAIN_VCPU_MAXIMUM;
            // The current count can never exceed the maximum: order matters.
            if v > dom.vcpus_flags(max as _)? {
                dom.set_vcpus_flags(v, max as _)?;
                dom.set_vcpus_flags(v, cfg as _)?;
            } else {
                dom.set_vcpus_flags(v, cfg as _)?;
                dom.set_vcpus_flags(v, max as _)?;
            }
        }
        if let Some(m) = req.memory_mib {
            if m < 128 {
                return Err(ApiError::BadRequest("la memoria mínima es 128 MiB".into()));
            }
            let kib = m * KIB_PER_MIB;
            let cfg = sys::VIR_DOMAIN_MEM_CONFIG;
            let max = sys::VIR_DOMAIN_MEM_CONFIG | sys::VIR_DOMAIN_MEM_MAXIMUM;
            if kib > dom.max_memory()? {
                dom.set_memory_flags(kib, max as _)?;
                dom.set_memory_flags(kib, cfg as _)?;
            } else {
                dom.set_memory_flags(kib, cfg as _)?;
                dom.set_memory_flags(kib, max as _)?;
            }
        }
        self.vm(uuid)
    }

    pub fn delete_vm(&self, uuid: &str, remove_disks: bool) -> ApiResult<()> {
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        let name = dom.name()?;
        let inactive_xml = dom.xml_desc(sys::VIR_DOMAIN_XML_INACTIVE as _)?;
        let disks = xml::parse_domain(&inactive_xml).map(|x| x.disks).unwrap_or_default();

        if dom.is_active()? {
            dom.destroy()?;
        }
        let basic = sys::VIR_DOMAIN_UNDEFINE_MANAGED_SAVE | sys::VIR_DOMAIN_UNDEFINE_SNAPSHOTS_METADATA;
        let full = basic | sys::VIR_DOMAIN_UNDEFINE_CHECKPOINTS_METADATA | sys::VIR_DOMAIN_UNDEFINE_NVRAM;
        // Some drivers reject the newer flags: fall back to the basic set.
        if let Err(e) = dom.undefine_flags(full as _) {
            tracing::debug!("undefine completo rechazado ({}); reintentando", e.message());
            dom.undefine_flags(basic as _)?;
        }
        self.cpu_samples.lock().unwrap().remove(uuid);

        if remove_disks {
            // Only volumes managed by a libvirt pool are deleted; ISOs (cdrom) never.
            for d in disks.iter().filter(|d| d.device == "disk") {
                let Some(src) = &d.source else { continue };
                match conn.lookup_storage_vol_by_path(src) {
                    Ok(vol) => {
                        if let Err(e) = vol.delete(0) {
                            tracing::warn!("no se pudo borrar {src}: {}", e.message());
                        }
                    }
                    Err(_) => tracing::warn!("{src} no pertenece a ningún pool; no se borra"),
                }
            }
        }
        tracing::info!("VM '{name}' eliminada");
        Ok(())
    }

    /// Inserts an ISO into the VM's CD/DVD drive, or ejects it (`None`).
    /// Works on running VMs too (the change is also saved to the config).
    pub fn set_media(&self, uuid: &str, iso_path: Option<String>) -> ApiResult<VmDetail> {
        if let Some(iso) = &iso_path {
            if !Path::new(iso).is_file() {
                return Err(ApiError::BadRequest(format!("no existe la imagen {iso}")));
            }
        }
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        let x = xml::parse_domain(&dom.xml_desc(sys::VIR_DOMAIN_XML_INACTIVE as _)?)
            .map_err(|e| ApiError::Internal(format!("XML del dominio no válido: {e}")))?;
        let cdrom = x
            .disks
            .iter()
            .find(|d| d.device == "cdrom")
            .ok_or_else(|| ApiError::Conflict("la VM no tiene unidad de CD/DVD".into()))?;
        let source = iso_path.as_deref().map(|p| format!("<source file='{}'/>", xml::escape(p))).unwrap_or_default();
        let dev_xml = format!(
            "<disk type='file' device='cdrom'><driver name='qemu' type='raw'/>{source}\
             <target dev='{}' bus='sata'/><readonly/></disk>",
            xml::escape(&cdrom.target)
        );
        let mut flags = sys::VIR_DOMAIN_AFFECT_CONFIG;
        if dom.is_active()? {
            flags |= sys::VIR_DOMAIN_AFFECT_LIVE;
        }
        dom.update_device_flags(&dev_xml, flags as _)?;
        tracing::info!("medio de {uuid}: {}", iso_path.as_deref().unwrap_or("expulsado"));
        self.vm(uuid)
    }

    /// Persistent (inactive) definition of a VM.
    pub fn inactive_xml(&self, uuid: &str) -> ApiResult<String> {
        let conn = self.conn()?;
        Ok(self.domain(&conn, uuid)?.xml_desc(sys::VIR_DOMAIN_XML_INACTIVE as _)?)
    }

    /// Applies or removes "hide the VM" on the persistent definition (next boot).
    pub fn set_hidden(&self, uuid: &str, hide: bool) -> ApiResult<()> {
        let current = self.inactive_xml(uuid)?;
        let os = xml::parse_domain(&current).map(|i| i.os).unwrap_or_default();
        let new = if hide {
            crate::stealth::apply(&current, os, uuid, &crate::stealth::Identity::from_host(), false)
        } else {
            crate::stealth::remove(&current)
        }
        .map_err(ApiError::Internal)?;
        if new != current {
            self.define_xml(&new)?;
            tracing::info!("VM {uuid}: {}", if hide { "oculta como PC físico" } else { "deja de ocultarse" });
        }
        Ok(())
    }

    /// (Re)defines a VM from XML.
    pub fn define_xml(&self, xml: &str) -> ApiResult<()> {
        let conn = self.conn()?;
        conn.define_domain_xml(xml)?;
        Ok(())
    }

    /// ISO path → name of a VM that has it inserted.
    pub fn isos_in_use(&self) -> ApiResult<HashMap<String, String>> {
        let conn = self.conn()?;
        let mut out = HashMap::new();
        for dom in conn.list_all_domains(0)? {
            let (Ok(name), Ok(xml)) = (dom.name(), dom.xml_desc(sys::VIR_DOMAIN_XML_INACTIVE as _)) else { continue };
            for d in xml::parse_domain(&xml).map(|i| i.disks).unwrap_or_default() {
                if let (true, Some(src)) = (d.device == "cdrom", d.source) {
                    out.insert(src, name.clone());
                }
            }
        }
        Ok(out)
    }

    // ---- host devices (Level 3) ------------------------------------------

    /// Which VM has each passed-through device (by VM name).
    pub fn assigned_devices(&self) -> ApiResult<HashMap<HostDev, String>> {
        let conn = self.conn()?;
        let mut out = HashMap::new();
        for dom in conn.list_all_domains(0)? {
            let (Ok(name), Ok(xml)) = (dom.name(), dom.xml_desc(sys::VIR_DOMAIN_XML_INACTIVE as _)) else { continue };
            if let Ok(info) = xml::parse_domain(&xml) {
                for h in info.hostdevs {
                    out.insert(h, name.clone());
                }
            }
        }
        Ok(out)
    }

    /// Gives a host device to a VM. Returns the VM plus warnings for the user.
    pub fn attach_hostdev(
        &self,
        uuid: &str,
        dev: HostDev,
        force: bool,
        devices: &Devices,
    ) -> ApiResult<(VmDetail, Vec<String>)> {
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        let vm_name = dom.name()?;
        let running = dom.is_active()?;
        let assigned = self.assigned_devices()?;
        if let Some(owner) = assigned.get(&dev) {
            return Err(ApiError::Conflict(format!("ese dispositivo ya está asignado a «{owner}»")));
        }
        let mut warnings = Vec::new();
        let mut to_attach = vec![dev.clone()];

        match &dev {
            HostDev::Pci { address } => {
                if running {
                    return Err(ApiError::Conflict("apaga la VM para asignarle un dispositivo PCI".into()));
                }
                if !devices.iommu_enabled() {
                    return Err(ApiError::Conflict(
                        "el IOMMU está desactivado: activa VT-d / AMD-Vi en la BIOS (MakiOS ya arranca con \
                         intel_iommu=on iommu=pt)"
                            .into(),
                    ));
                }
                let pci = devices.pci(&assigned);
                let d = pci
                    .iter()
                    .find(|d| &d.address == address)
                    .ok_or_else(|| ApiError::NotFound(format!("no existe el dispositivo PCI {address}")))?;
                if d.iommu_group.is_none() {
                    return Err(ApiError::Conflict(format!("{address} no pertenece a ningún grupo IOMMU")));
                }
                if d.boot_vga && !force {
                    return Err(ApiError::Conflict(
                        "es la tarjeta gráfica con la que arranca este equipo: si se la das a la VM, MakiOS se \
                         quedará sin pantalla mientras la VM esté encendida. Confírmalo para continuar."
                            .into(),
                    ));
                }
                // Other functions of the same card (e.g. the GPU's HDMI audio) go with it.
                let slot = &address[..address.len() - 1];
                for m in &d.group_members {
                    let member = pci.iter().find(|p| &p.address == m);
                    if m.starts_with(slot) && member.is_some_and(|p| p.assigned_to.is_none()) {
                        to_attach.push(HostDev::Pci { address: m.clone() });
                    } else if member.is_some() {
                        warnings.push(format!(
                            "{m} comparte el grupo IOMMU {} y no se podrá usar en el anfitrión mientras la VM \
                             esté encendida",
                            d.iommu_group.unwrap_or(0)
                        ));
                    }
                }
            }
            HostDev::Usb { vendor_id, product_id } => {
                let usb = devices.usb(&assigned);
                let d = usb.iter().find(|u| &u.vendor_id == vendor_id && &u.product_id == product_id);
                if d.is_some_and(|u| u.input) && !force {
                    return Err(ApiError::Conflict(
                        "es un dispositivo de entrada (teclado, ratón...): el anfitrión dejará de recibirlo \
                         mientras la VM lo tenga. Confírmalo para continuar."
                            .into(),
                    ));
                }
                if d.is_none() {
                    warnings.push("el dispositivo no está conectado ahora; se usará cuando lo conectes".into());
                }
            }
        }

        let mut flags = sys::VIR_DOMAIN_AFFECT_CONFIG;
        if running {
            flags |= sys::VIR_DOMAIN_AFFECT_LIVE;
        }
        for d in &to_attach {
            let xml =
                d.to_xml().ok_or_else(|| ApiError::BadRequest("identificador de dispositivo no válido".into()))?;
            dom.attach_device_flags(&xml, flags as _)?;
        }
        tracing::info!("dispositivos asignados a «{vm_name}»: {to_attach:?}");
        Ok((self.vm(uuid)?, warnings))
    }

    /// Takes a passed-through device back from a VM.
    pub fn detach_hostdev(&self, uuid: &str, dev: HostDev) -> ApiResult<VmDetail> {
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        let xml = dev.to_xml().ok_or_else(|| ApiError::BadRequest("identificador de dispositivo no válido".into()))?;
        let running = dom.is_active()?;
        if running && matches!(dev, HostDev::Pci { .. }) {
            return Err(ApiError::Conflict("apaga la VM para quitarle un dispositivo PCI".into()));
        }
        let mut flags = sys::VIR_DOMAIN_AFFECT_CONFIG;
        if running {
            flags |= sys::VIR_DOMAIN_AFFECT_LIVE;
        }
        dom.detach_device_flags(&xml, flags as _)?;
        self.vm(uuid)
    }

    // ---- resource management (Level 3) --------------------------------

    /// Resource policy stored in the VM's metadata (defaults if none).
    pub fn policy(&self, uuid: &str) -> ApiResult<ResourcePolicy> {
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        Ok(Self::read_policy(&dom, sys::VIR_DOMAIN_AFFECT_CONFIG))
    }

    fn read_policy(dom: &Domain, flags: u32) -> ResourcePolicy {
        dom.metadata(sys::VIR_DOMAIN_METADATA_ELEMENT as i32, Some(RES_NS), flags)
            .map(|x| ResourcePolicy::from_xml(&x))
            .unwrap_or_default()
    }

    pub fn set_policy(&self, uuid: &str, policy: &ResourcePolicy) -> ApiResult<()> {
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        if let Some(min) = policy.min_memory_mib {
            let max_mib = dom.max_memory()? / KIB_PER_MIB;
            if min < 256 || min > max_mib {
                return Err(ApiError::BadRequest(format!("la memoria mínima debe estar entre 256 y {max_mib} MiB")));
            }
        }
        let mut flags = sys::VIR_DOMAIN_AFFECT_CONFIG;
        if dom.is_active()? {
            flags |= sys::VIR_DOMAIN_AFFECT_LIVE;
        }
        dom.set_metadata(
            sys::VIR_DOMAIN_METADATA_ELEMENT as i32,
            Some(&policy.to_xml()),
            Some(RES_KEY),
            Some(RES_NS),
            flags,
        )?;
        tracing::info!("política de recursos de {uuid}: {policy:?}");
        Ok(())
    }

    /// Running (or paused) VMs with what the resource planner needs.
    pub fn resource_inputs(&self) -> ApiResult<Vec<VmInput>> {
        let conn = self.conn()?;
        let mut out = Vec::new();
        for dom in conn.list_all_domains(sys::VIR_CONNECT_LIST_DOMAINS_ACTIVE)? {
            let (Ok(uuid), Ok(info)) = (dom.uuid_string(), dom.info()) else { continue };
            let paused = VmState::from_libvirt(info.state) == VmState::Paused;
            let used_kib = dom.memory_stats(0).ok().and_then(|stats| {
                let get = |tag: u32| stats.iter().find(|s| s.tag == tag).map(|s| s.val);
                let available = get(sys::VIR_DOMAIN_MEMORY_STAT_AVAILABLE as u32)?;
                let free = get(sys::VIR_DOMAIN_MEMORY_STAT_USABLE as u32)
                    .or_else(|| get(sys::VIR_DOMAIN_MEMORY_STAT_UNUSED as u32))?;
                Some(available.saturating_sub(free))
            });
            out.push(VmInput {
                policy: Self::read_policy(&dom, sys::VIR_DOMAIN_AFFECT_LIVE),
                vcpus: info.nr_virt_cpu,
                paused,
                mem: MemInfo { max_kib: info.max_mem, current_kib: info.memory, used_kib },
                uuid,
            });
        }
        Ok(out)
    }

    /// Applies the parts of `want` that differ from `have` to a running VM.
    /// Returns whether CPU weights could be applied (false without cgroups).
    pub fn apply_desired(
        &self,
        uuid: &str,
        want: &Desired,
        have: Option<&Desired>,
        host_cpus: u32,
        try_shares: bool,
    ) -> ApiResult<bool> {
        let conn = self.conn()?;
        let dom = self.domain(&conn, uuid)?;
        let live = sys::VIR_DOMAIN_AFFECT_LIVE;
        if have.is_none() {
            // Ask the guest balloon driver for memory statistics every 5 s.
            let _ = dom.set_memory_stats_period(5, live as _);
        }
        if have.map(|h| &h.vcpu_pins) != Some(&want.vcpu_pins) {
            for (i, cpus) in want.vcpu_pins.iter().enumerate() {
                dom.pin_vcpu_flags(i as u32, &cpumap(cpus, host_cpus), live)?;
            }
        }
        if have.map(|h| &h.emulator_pin) != Some(&want.emulator_pin) && !want.emulator_pin.is_empty() {
            dom.pin_emulator(&cpumap(&want.emulator_pin, host_cpus), live)?;
        }
        if let Some(kib) = want.memory_kib {
            if have.and_then(|h| h.memory_kib) != Some(kib) {
                dom.set_memory_flags(kib, live as _)?;
            }
        }
        let mut shares_ok = true;
        if try_shares && have.map(|h| h.shares) != Some(want.shares) {
            let info = virt::domain::SchedulerInfo { cpu_shares: Some(want.shares), ..Default::default() };
            if let Err(e) = dom.set_scheduler_parameters_flags(&info, live as _) {
                tracing::debug!("cpu_shares no aplicable: {}", e.message());
                shares_ok = false;
            }
        }
        Ok(shares_ok)
    }

    /// Returns the (address, port) of the VM's running VNC server.
    pub fn vnc_endpoint(&self, uuid: &str) -> ApiResult<(String, u16)> {
        let detail = self.vm(uuid)?;
        let g = detail
            .graphics
            .filter(|g| g.kind == "vnc")
            .ok_or_else(|| ApiError::NotFound("la VM no tiene pantalla VNC".into()))?;
        let port = g.port.ok_or_else(|| ApiError::Conflict("la VM no está en ejecución".into()))?;
        let host = match g.listen.as_str() {
            "" | "0.0.0.0" | "::" => "127.0.0.1".to_string(),
            other => other.to_string(),
        };
        Ok((host, port))
    }

    /// Lists ISO images available for installation.
    pub fn list_media(&self) -> ApiResult<Vec<Media>> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut push = |path: String, size: u64| {
            if seen.insert(path.clone()) {
                let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                out.push(Media { name, path, size_bytes: size });
            }
        };
        for dir in &self.cfg.iso_dirs {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("iso")) {
                    let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                    push(p.to_string_lossy().into_owned(), size);
                }
            }
        }
        if let Ok(conn) = self.conn() {
            for pool in conn.list_all_storage_pools(sys::VIR_CONNECT_LIST_STORAGE_POOLS_ACTIVE as _).unwrap_or_default()
            {
                let _ = pool.refresh(0);
                for vol in pool.list_all_volumes(0).unwrap_or_default() {
                    let (Ok(path), Ok(info)) = (vol.path(), vol.info()) else { continue };
                    if path.to_ascii_lowercase().ends_with(".iso") {
                        push(path, info.capacity);
                    }
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg() -> Config {
        Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            libvirt_uri: "test:///default".into(),
            ui_dir: None,
            iso_dirs: vec![],
            storage_pool: "default-pool".into(),
            storage_path: "/default-pool".into(),
            allowed_hosts: vec![],
            state_dir: std::env::temp_dir(),
            power: false,
        }
    }

    #[test]
    fn names_are_validated() {
        assert!(validate_name("win11-gaming_2.0").is_ok());
        for bad in ["", ".hidden", "a b", "x/../y", "ñ", &"a".repeat(65)] {
            assert!(validate_name(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    /// Exercises the whole lifecycle against libvirt's built-in mock driver.
    #[test]
    fn lifecycle_on_test_driver() {
        let lv = Libvirt::new(test_cfg());
        let host = lv.host_info().expect("host info");
        assert!(host.cpus > 0);

        let vm = lv
            .create_vm(CreateVm {
                name: "maki-test".into(),
                os: OsFamily::Linux,
                vcpus: 2,
                memory_mib: 512,
                disk_gib: 1,
                iso_path: None,
                start: false,
                uefi: None,
                tpm: None,
            })
            .expect("create");
        assert_eq!(vm.summary.state, VmState::Shutoff);
        assert_eq!(vm.summary.vcpus, 2);
        assert!(lv.list_vms().unwrap().iter().any(|v| v.uuid == vm.summary.uuid));

        let uuid = vm.summary.uuid.clone();
        let vm = lv.update_resources(&uuid, UpdateResources { vcpus: Some(4), memory_mib: Some(1024) }).unwrap();
        assert_eq!(vm.summary.vcpus, 4);
        assert_eq!(vm.summary.memory_mib, 1024);

        lv.action(&uuid, Action::Start).unwrap();
        assert_eq!(lv.vm(&uuid).unwrap().summary.state, VmState::Running);
        assert!(matches!(
            lv.update_resources(&uuid, UpdateResources { vcpus: Some(1), memory_mib: None }),
            Err(ApiError::Conflict(_))
        ));
        lv.action(&uuid, Action::Pause).unwrap();
        assert_eq!(lv.vm(&uuid).unwrap().summary.state, VmState::Paused);
        lv.action(&uuid, Action::Resume).unwrap();
        lv.action(&uuid, Action::Destroy).unwrap();
        assert_eq!(lv.vm(&uuid).unwrap().summary.state, VmState::Shutoff);

        assert!(matches!(
            lv.create_vm(CreateVm {
                name: "maki-test".into(),
                os: OsFamily::Linux,
                vcpus: 1,
                memory_mib: 256,
                disk_gib: 1,
                iso_path: None,
                start: false,
                uefi: None,
                tpm: None,
            }),
            Err(ApiError::Conflict(_))
        ));

        lv.delete_vm(&uuid, true).unwrap();
        assert!(matches!(lv.vm(&uuid), Err(ApiError::NotFound(_))));
        assert!(matches!(lv.vm("not-a-uuid"), Err(ApiError::BadRequest(_))));
    }
}
