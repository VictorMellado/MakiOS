// SPDX-License-Identifier: GPL-3.0-or-later
//! "Hide the VM": makes a guest look like a physical PC to applications that
//! check whether they run in a virtual machine (anti-cheat, licensing, drivers).
//!
//! Only changes that cost no performance are applied:
//! - firmware tables (SMBIOS) copied from the host: BIOS, system, board, chassis,
//!   with per-VM serial numbers;
//! - ACPI tables with a real OEM id instead of QEMU's "BOCHS/BXPC";
//! - disk serial numbers and, on SATA, the host disk's model instead of
//!   "QEMU HARDDISK" / "QEMU DVD-ROM";
//! - a network card MAC from a real vendor instead of QEMU's 52:54:00;
//! - no virtio RNG device;
//! - Windows: KVM signature hidden and a neutral Hyper-V vendor id. Windows does
//!   not use KVM's paravirtual features, and the Hyper-V ones stay on.
//! - Performance mode with "native TSC" (optional, `perf_native_tsc`), every
//!   guest: KVM signature hidden and the invariant TSC exposed
//!   (`migratable='off'`). Linux loses kvm-clock but uses the TSC, just as fast
//!   and trusted thanks to the invariant flag; PV spinlocks, TLB flush and steal
//!   time only matter when VMs share CPUs, which never happens there. Such a VM
//!   cannot be saved to disk (QEMU blocks migrating an invariant TSC), hence
//!   optional: without it Linux guests keep the KVM signature.
//!
//! Deliberately NOT done because it costs performance:
//! - Outside performance mode, Linux guests keep the KVM signature: hiding it
//!   disables kvm-clock, PV spinlocks, PV TLB flush and steal time accounting,
//!   which matter when several VMs share the CPUs.
//! - The CPUID "hypervisor" bit stays on: without it Windows turns off every
//!   Hyper-V enlightenment (timers, APIC, spinlocks).
//! - virtio devices (disk, network, GPU) stay: emulated hardware is far slower.
//!
//! `apply` and `remove` are idempotent and only touch what they add, so a VM can
//! be switched on and off; changes take effect on the next boot.

use std::fs;
use std::path::Path;

use crate::xml::{self, element_range, insert_after, OsFamily};

const QEMU_NS: &str = "http://libvirt.org/schemas/domain/qemu/1.0";
/// Prefix of the user aliases we give to SATA drives (to override their model).
const ALIAS_PREFIX: &str = "ua-maki-sata";
/// MAC prefix QEMU/libvirt use by default, and the one we use instead (Intel).
const QEMU_OUI: &str = "52:54:00";
const REAL_OUI: &str = "00:1b:21";
/// ACPI OEM ids of AMI firmware, the most common on desktop boards.
const ACPI_OEM_ID: &str = "ALASKA";
const ACPI_OEM_TABLE_ID: &str = "A M I";
const RNG: &str = "<rng model='virtio'><backend model='random'>/dev/urandom</backend></rng>";

/// The host's identity (from its SMBIOS tables) that guests will report.
#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    pub bios_vendor: String,
    pub bios_version: String,
    pub bios_date: String,
    pub sys_vendor: String,
    pub product: String,
    pub product_version: String,
    pub family: String,
    pub sku: String,
    pub board_vendor: String,
    pub board_name: String,
    pub board_version: String,
    pub chassis_vendor: String,
    /// Model reported for SATA disks.
    pub disk_model: String,
    /// CPU vendor string, reused as the Hyper-V vendor id (12 chars).
    pub cpu_vendor: String,
}

impl Identity {
    /// Generic desktop values, used when the host itself is a VM or has no DMI data.
    pub fn generic() -> Self {
        Self {
            bios_vendor: "American Megatrends Inc.".into(),
            bios_version: "1.40".into(),
            bios_date: "03/14/2024".into(),
            sys_vendor: "System manufacturer".into(),
            product: "System Product Name".into(),
            product_version: "System Version".into(),
            family: "To be filled by O.E.M.".into(),
            sku: "SKU".into(),
            board_vendor: "ASUSTeK COMPUTER INC.".into(),
            board_name: "PRIME B550-PLUS".into(),
            board_version: "Rev X.0x".into(),
            chassis_vendor: "Default string".into(),
            disk_model: "Samsung SSD 870 EVO 1TB".into(),
            cpu_vendor: "GenuineIntel".into(),
        }
    }

    /// Reads `/sys/class/dmi/id`, the host disks and the CPU vendor.
    pub fn from_host() -> Self {
        Self::read(Path::new("/sys/class/dmi/id"), Path::new("/sys/block"), Path::new("/proc/cpuinfo"))
    }

    fn read(dmi: &Path, blocks: &Path, cpuinfo: &Path) -> Self {
        let g = Self::generic();
        let get = |name: &str, fallback: &str| {
            let v = fs::read_to_string(dmi.join(name)).unwrap_or_default().trim().to_string();
            if v.is_empty() {
                fallback.to_string()
            } else {
                v
            }
        };
        let cpu_vendor = fs::read_to_string(cpuinfo)
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("vendor_id"))
                    .and_then(|l| l.split(':').nth(1))
                    .map(|v| v.trim().to_string())
            })
            .filter(|v| v.len() == 12)
            .unwrap_or(g.cpu_vendor.clone());
        let disk_model = host_disk_model(blocks).unwrap_or(g.disk_model.clone());
        let sys_vendor = get("sys_vendor", "");
        let product = get("product_name", "");
        if sys_vendor.is_empty() || looks_virtual(&sys_vendor) || looks_virtual(&product) {
            // A nested MakiOS (or a host without SMBIOS): do not copy "QEMU".
            return Self { disk_model, cpu_vendor, ..g };
        }
        Self {
            bios_vendor: get("bios_vendor", &g.bios_vendor),
            bios_version: get("bios_version", &g.bios_version),
            bios_date: get("bios_date", &g.bios_date),
            product_version: get("product_version", &g.product_version),
            family: get("product_family", &g.family),
            sku: get("product_sku", &g.sku),
            board_vendor: get("board_vendor", &sys_vendor),
            board_name: get("board_name", &product),
            board_version: get("board_version", &g.board_version),
            chassis_vendor: get("chassis_vendor", &sys_vendor),
            sys_vendor,
            product,
            disk_model,
            cpu_vendor,
        }
    }
}

fn looks_virtual(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    ["qemu", "bochs", "kvm", "vmware", "virtualbox", "innotek", "xen", "standard pc", "virtual machine", "parallels"]
        .iter()
        .any(|v| s.contains(v))
}

/// Model of the host's first real disk (SATA or NVMe).
fn host_disk_model(blocks: &Path) -> Option<String> {
    let mut names: Vec<String> =
        fs::read_dir(blocks).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
        .iter()
        .filter(|n| n.starts_with("sd") || n.starts_with("nvme"))
        .filter(|n| fs::read_to_string(blocks.join(n).join("removable")).map(|r| r.trim() == "0").unwrap_or(true))
        .filter_map(|n| fs::read_to_string(blocks.join(n).join("device/model")).ok())
        .map(|m| m.trim().to_string())
        .find(|m| !m.is_empty() && !looks_virtual(m))
}

/// Deterministic per-VM serial number: `len` chars of [0-9A-Z].
fn serial(uuid: &str, salt: &str, len: usize) -> String {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut out = String::with_capacity(len);
    for round in 0u8.. {
        for b in uuid.bytes().chain(salt.bytes()).chain([round]) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        let mut v = h;
        for _ in 0..8 {
            out.push(ALPHABET[(v % 36) as usize] as char);
            v /= 36;
            if out.len() == len {
                return out;
            }
        }
    }
    unreachable!()
}

fn entry(name: &str, value: &str) -> String {
    format!("<entry name='{name}'>{}</entry>", xml::escape(value))
}

fn sysinfo(id: &Identity, uuid: &str) -> String {
    format!(
        "<sysinfo type='smbios'><bios>{}{}{}</bios><system>{}{}{}{}{}{}</system>\
         <baseBoard>{}{}{}{}</baseBoard><chassis>{}{}</chassis></sysinfo>",
        entry("vendor", &id.bios_vendor),
        entry("version", &id.bios_version),
        entry("date", &id.bios_date),
        entry("manufacturer", &id.sys_vendor),
        entry("product", &id.product),
        entry("version", &id.product_version),
        entry("serial", &serial(uuid, "system", 15)),
        entry("sku", &id.sku),
        entry("family", &id.family),
        entry("manufacturer", &id.board_vendor),
        entry("product", &id.board_name),
        entry("version", &id.board_version),
        entry("serial", &serial(uuid, "board", 15)),
        entry("manufacturer", &id.chassis_vendor),
        entry("serial", &serial(uuid, "chassis", 12)),
    )
}

/// Byte ranges of every `<tag ...>...</tag>` element.
fn all_ranges(doc: &str, tag: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some((a, b)) = element_range(&doc[from..], tag) {
        out.push((from + a, from + b));
        from += b;
    }
    out
}

fn remove_all(doc: &mut String, tag: &str) {
    while let Some((a, b)) = element_range(doc, tag) {
        doc.replace_range(a..b, "");
    }
}

/// Removes everything `apply` adds (keeps the VM's own config).
fn strip(doc: &mut String) {
    remove_all(doc, "sysinfo");
    remove_all(doc, "smbios");
    remove_all(doc, "kvm");
    remove_all(doc, "vendor_id");
    remove_all(doc, "qemu:commandline");
    remove_all(doc, "qemu:override");
    // Disk serials and our aliases (only inside <disk> elements).
    for (a, b) in all_ranges(doc, "disk").into_iter().rev() {
        let mut disk = doc[a..b].to_string();
        remove_all(&mut disk, "serial");
        while let Some(p) = disk.find(&format!("<alias name='{ALIAS_PREFIX}")) {
            let end = p + disk[p..].find("/>").map_or(0, |e| e + 2);
            disk.replace_range(p..end, "");
        }
        doc.replace_range(a..b, &disk);
    }
}

/// Makes the VM definition `doc` look like a physical PC (see module docs).
/// `native_tsc`: performance mode with the invariant TSC (see module docs).
pub fn apply(doc: &str, os: OsFamily, uuid: &str, id: &Identity, native_tsc: bool) -> Result<String, String> {
    let mut doc = doc.to_string();
    strip(&mut doc);
    let open_tag = &doc[..doc.find('>').unwrap_or(0)];
    let kvm = open_tag.contains("type='kvm'") || open_tag.contains("type=\"kvm\"");

    // SMBIOS.
    if !insert_after(&mut doc, "</os>", &sysinfo(id, uuid)) {
        return Err("falta </os>".into());
    }
    let p = doc.find("</os>").ok_or("falta </os>")?;
    doc.insert_str(p, "<smbios mode='sysinfo'/>");

    // Hypervisor signatures: Windows always, other guests only with the native
    // TSC in performance mode (no cost in either case, see module docs).
    if kvm && native_tsc {
        let n = doc.matches("migratable='on'").count();
        if n == 0 && !doc.contains("migratable='off'") {
            return Err("la CPU de la VM no es host-passthrough".into());
        }
        doc = doc.replacen("migratable='on'", "migratable='off'", n);
    }
    if kvm && (os == OsFamily::Windows || native_tsc) {
        if let Some(p) = doc.find("</hyperv>") {
            let vendor = format!("<vendor_id state='on' value='{}'/>", xml::escape(&id.cpu_vendor));
            doc.insert_str(p, &vendor);
        }
        match doc.find("</features>") {
            Some(p) => doc.insert_str(p, "<kvm><hidden state='on'/></kvm>"),
            None => return Err("falta </features>".into()),
        }
    }

    // Disks: serial numbers; SATA ones get a real model through an alias.
    let mut overrides = String::new();
    let mut n = 0;
    for (a, b) in all_ranges(&doc, "disk").into_iter().rev() {
        let mut disk = doc[a..b].to_string();
        let cdrom = disk.contains("device='cdrom'") || disk.contains("device=\"cdrom\"");
        let sata = disk.contains("bus='sata'") || disk.contains("bus=\"sata\"");
        let Some(close) = disk.rfind("</disk>") else { continue };
        let mut extra = String::new();
        if !cdrom {
            // Salted with the target (vda, sda…) so it survives redefinitions.
            let target = disk.split("<target dev='").nth(1).and_then(|s| s.split('\'').next()).unwrap_or("disk");
            extra.push_str(&format!("<serial>{}</serial>", serial(uuid, target, 20)));
        }
        if sata && !disk.contains("<alias") {
            let alias = format!("{ALIAS_PREFIX}{n}");
            n += 1;
            extra.push_str(&format!("<alias name='{alias}'/>"));
            let model = if cdrom { "HL-DT-ST DVDRAM GH24NSD1" } else { id.disk_model.as_str() };
            overrides.push_str(&format!(
                "<qemu:device alias='{alias}'><qemu:frontend>\
                 <qemu:property name='model' type='string' value='{}'/>\
                 </qemu:frontend></qemu:device>",
                xml::escape(model)
            ));
        }
        disk.insert_str(close, &extra);
        doc.replace_range(a..b, &disk);
    }

    // Network cards: a real vendor's MAC (keeps the rest of the address).
    doc = doc.replace(&format!("<mac address='{QEMU_OUI}:"), &format!("<mac address='{REAL_OUI}:"));

    // No virtio RNG (a QEMU-only device; guests have RDRAND and jitter entropy).
    remove_all(&mut doc, "rng");

    // ACPI OEM ids and SATA models: QEMU options libvirt has no element for.
    {
        ensure_qemu_ns(&mut doc)?;
        let mut q = format!(
            "<qemu:commandline><qemu:arg value='-machine'/>\
             <qemu:arg value='x-oem-id={ACPI_OEM_ID},x-oem-table-id={ACPI_OEM_TABLE_ID}'/></qemu:commandline>"
        );
        if !overrides.is_empty() {
            q.push_str(&format!("<qemu:override>{overrides}</qemu:override>"));
        }
        let p = doc.rfind("</domain>").ok_or("falta </domain>")?;
        doc.insert_str(p, &q);
    }

    roxmltree::Document::parse(&doc).map_err(|e| format!("XML no válido tras ocultar la VM: {e}"))?;
    Ok(doc)
}

/// Undoes `apply`: back to a regular VM definition.
pub fn remove(doc: &str) -> Result<String, String> {
    let mut doc = doc.to_string();
    strip(&mut doc);
    doc = doc.replace(&format!("<mac address='{REAL_OUI}:"), &format!("<mac address='{QEMU_OUI}:"));
    if !doc.contains("<rng") {
        let p = doc.rfind("</devices>").ok_or("falta </devices>")?;
        doc.insert_str(p, RNG);
    }
    roxmltree::Document::parse(&doc).map_err(|e| format!("XML no válido: {e}"))?;
    Ok(doc)
}

/// Whether QEMU will refuse to save this (running) VM to disk: the invariant
/// TSC exposed in performance mode cannot be migrated.
pub fn blocks_save(doc: &str) -> bool {
    doc.contains("migratable='off'") || doc.contains("migratable=\"off\"")
}

/// Whether a definition has been through `apply`.
pub fn is_applied(doc: &str) -> bool {
    doc.contains("<smbios mode='sysinfo'/>") || doc.contains("<smbios mode=\"sysinfo\"/>")
}

fn ensure_qemu_ns(doc: &mut String) -> Result<(), String> {
    if doc.contains(QEMU_NS) {
        return Ok(());
    }
    let p = doc.find("<domain").ok_or("falta <domain>")? + "<domain".len();
    doc.insert_str(p, &format!(" xmlns:qemu='{QEMU_NS}'"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::{render_domain, DomainSpec, NetworkMode};

    fn domain(os: OsFamily) -> String {
        let x = render_domain(&DomainSpec {
            name: "w".into(),
            uuid: "6f0e3a7c-1111-4222-8333-944455556666".into(),
            os,
            vcpus: 4,
            memory_mib: 4096,
            disk_path: "/var/lib/libvirt/images/w.qcow2".into(),
            iso_path: Some("/isos/w.iso".into()),
            network: NetworkMode::Libvirt("default".into()),
            domain_type: "kvm",
            uefi: true,
            secure_boot: true,
            tpm: true,
        });
        // libvirt adds a MAC on define.
        x.replace("<source network='default'/>", "<mac address='52:54:00:ab:cd:ef'/><source network='default'/>")
    }

    #[test]
    fn windows_is_hidden_and_restorable() {
        let id = Identity::generic();
        let orig = domain(OsFamily::Windows);
        let x = apply(&orig, OsFamily::Windows, "u", &id, false).unwrap();
        assert!(is_applied(&x));
        assert!(x.contains("<kvm><hidden state='on'/></kvm>"));
        assert!(x.contains("<vendor_id state='on' value='GenuineIntel'/>"));
        assert!(x.contains("<entry name='manufacturer'>System manufacturer</entry>"));
        assert!(x.contains("<mac address='00:1b:21:ab:cd:ef'/>"));
        assert!(x.contains("x-oem-id=ALASKA"));
        assert_eq!(x.matches("<qemu:device alias=").count(), 2, "SATA disk and CD-ROM");
        assert!(x.contains("value='Samsung SSD 870 EVO 1TB'"));
        assert!(x.contains("<serial>"));
        assert!(!x.contains("<rng"));
        assert!(!x.contains("name='hypervisor'"), "the hypervisor bit is kept (performance)");
        // Idempotent.
        assert_eq!(apply(&x, OsFamily::Windows, "u", &id, false).unwrap(), x);
        // Reversible.
        let back = remove(&x).unwrap();
        assert!(!is_applied(&back));
        for gone in ["<kvm>", "vendor_id", "<sysinfo", "qemu:", "<serial>", ALIAS_PREFIX, "00:1b:21"] {
            assert!(!back.contains(gone), "{gone} left behind");
        }
        assert!(back.contains("<rng") && back.contains("52:54:00:ab:cd:ef"));
    }

    #[test]
    fn linux_keeps_kvm_paravirtualization() {
        let x = apply(&domain(OsFamily::Linux), OsFamily::Linux, "u", &Identity::generic(), false).unwrap();
        assert!(is_applied(&x));
        assert!(!x.contains("<kvm>"), "hiding KVM disables kvm-clock and PV features in Linux");
        // virtio disk: serial only, no model override for it (the CD-ROM is SATA).
        assert_eq!(x.matches("<qemu:device alias=").count(), 1);
    }

    #[test]
    fn performance_mode_hides_kvm_for_every_guest() {
        let x = apply(&domain(OsFamily::Linux), OsFamily::Linux, "u", &Identity::generic(), true).unwrap();
        assert!(x.contains("<kvm><hidden state='on'/></kvm>"));
        assert!(x.contains("migratable='off'") && !x.contains("migratable='on'"), "invariant TSC exposed");
        assert!(!x.contains("vendor_id"), "no Hyper-V on Linux");
        assert!(blocks_save(&x));
        assert!(!blocks_save(&domain(OsFamily::Linux)));
    }

    #[test]
    fn serials_are_stable_and_distinct() {
        assert_eq!(serial("a", "system", 15), serial("a", "system", 15));
        assert_ne!(serial("a", "system", 15), serial("b", "system", 15));
        assert_eq!(serial("a", "x", 20).len(), 20);
    }

    #[test]
    fn virtual_hosts_are_not_copied() {
        let dir = std::env::temp_dir().join(format!("makid-dmi-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("sys_vendor"), "QEMU\n").unwrap();
        fs::write(dir.join("product_name"), "Standard PC (Q35 + ICH9, 2009)\n").unwrap();
        let id = Identity::read(&dir, &dir.join("none"), &dir.join("none"));
        assert_eq!(id.sys_vendor, Identity::generic().sys_vendor);
        fs::write(dir.join("sys_vendor"), "Micro-Star International Co., Ltd.\n").unwrap();
        fs::write(dir.join("product_name"), "MS-7C02\n").unwrap();
        let id = Identity::read(&dir, &dir.join("none"), &dir.join("none"));
        assert_eq!(id.product, "MS-7C02");
        assert_eq!(id.board_name, "MS-7C02", "missing board fields fall back to the system ones");
        let _ = fs::remove_dir_all(&dir);
    }
}
