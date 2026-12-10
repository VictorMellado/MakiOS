// SPDX-License-Identifier: GPL-3.0-or-later
//! Host devices that can be given to a VM: PCI (GPU passthrough via VFIO) and USB.
//!
//! Everything is read from sysfs. Assignment uses libvirt `<hostdev managed='yes'>`,
//! so libvirt itself detaches the device from its host driver (binding it to
//! vfio-pci) when the VM starts and gives it back when the VM stops.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct PciDevice {
    /// `0000:01:00.0`
    pub address: String,
    pub vendor_id: String,
    pub device_id: String,
    pub vendor: Option<String>,
    pub name: Option<String>,
    /// gpu, audio, usb, network, storage, other
    pub kind: &'static str,
    pub driver: Option<String>,
    pub iommu_group: Option<u32>,
    /// Other devices in the same IOMMU group (they move to the VM together).
    pub group_members: Vec<String>,
    /// Firmware chose it for the boot display: probably what the host shows its desktop on.
    pub boot_vga: bool,
    pub assigned_to: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsbDevice {
    pub bus: u32,
    pub device: u32,
    pub vendor_id: String,
    pub product_id: String,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    /// Keyboard, mouse, gamepad...: the host loses it while the VM has it.
    pub input: bool,
    pub assigned_to: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct HostDevices {
    /// IOMMU groups exist (VT-d / AMD-Vi enabled): PCI passthrough possible.
    pub iommu: bool,
    pub pci: Vec<PciDevice>,
    pub usb: Vec<UsbDevice>,
}

/// A device attached (or to attach) to a VM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum HostDev {
    Pci { address: String },
    Usb { vendor_id: String, product_id: String },
}

impl HostDev {
    /// libvirt `<hostdev>` element.
    pub fn to_xml(&self) -> Option<String> {
        match self {
            HostDev::Pci { address } => {
                let (domain, bus, slot, function) = split_pci(address)?;
                Some(format!(
                    "<hostdev mode='subsystem' type='pci' managed='yes'><source>\
                     <address domain='0x{domain}' bus='0x{bus}' slot='0x{slot}' function='0x{function}'/>\
                     </source></hostdev>"
                ))
            }
            HostDev::Usb { vendor_id, product_id } => {
                let ok = |s: &str| s.len() == 4 && s.chars().all(|c| c.is_ascii_hexdigit());
                (ok(vendor_id) && ok(product_id)).then(|| {
                    format!(
                        "<hostdev mode='subsystem' type='usb' managed='yes'><source>\
                         <vendor id='0x{vendor_id}'/><product id='0x{product_id}'/></source></hostdev>"
                    )
                })
            }
        }
    }
}

/// `0000:01:00.0` → ("0000", "01", "00", "0"), validated.
pub fn split_pci(address: &str) -> Option<(String, String, String, String)> {
    let (dom, rest) = address.split_once(':')?;
    let (bus, rest) = rest.split_once(':')?;
    let (slot, func) = rest.split_once('.')?;
    let hex = |s: &str, n: usize| s.len() == n && s.chars().all(|c| c.is_ascii_hexdigit());
    (hex(dom, 4) && hex(bus, 2) && hex(slot, 2) && hex(func, 1))
        .then(|| (dom.to_lowercase(), bus.to_lowercase(), slot.to_lowercase(), func.to_lowercase()))
}

/// Vendor/device names from the hwdata databases (`pci.ids`, `usb.ids`).
#[derive(Default)]
struct IdsDb {
    vendors: HashMap<String, String>,
    devices: HashMap<(String, String), String>,
}

impl IdsDb {
    fn load(path: &Path) -> Self {
        let mut db = Self::default();
        let Ok(text) = std::fs::read(path) else { return db };
        let text = String::from_utf8_lossy(&text);
        let mut vendor: Option<String> = None;
        for line in text.lines() {
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            if line.starts_with("C ") {
                break; // device classes section
            }
            if let Some(rest) = line.strip_prefix('\t') {
                if rest.starts_with('\t') {
                    continue; // subsystems
                }
                if let (Some(v), Some((id, name))) = (&vendor, rest.split_once("  ")) {
                    db.devices.insert((v.clone(), id.to_lowercase()), name.trim().to_string());
                }
            } else if let Some((id, name)) = line.split_once("  ") {
                let id = id.to_lowercase();
                db.vendors.insert(id.clone(), name.trim().to_string());
                vendor = Some(id);
            }
        }
        db
    }

    fn names(&self, vendor: &str, device: &str) -> (Option<String>, Option<String>) {
        (self.vendors.get(vendor).cloned(), self.devices.get(&(vendor.to_string(), device.to_string())).cloned())
    }
}

pub struct Devices {
    sysfs: PathBuf,
    hwdata: PathBuf,
}

fn read(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn link_name(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_link(p).ok().and_then(|t| t.file_name().map(|n| n.to_string_lossy().into_owned()))
}

fn pci_kind(class: u32) -> &'static str {
    match class >> 16 {
        0x03 => "gpu",
        0x04 => "audio",
        0x02 => "network",
        0x01 => "storage",
        0x0c if (class >> 8) & 0xff == 0x03 => "usb",
        _ => "other",
    }
}

impl Devices {
    pub fn new() -> Self {
        let env = |k: &str, d: &str| std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.into());
        Self { sysfs: env("MAKID_SYSFS", "/sys").into(), hwdata: env("MAKID_HWDATA", "/usr/share/hwdata").into() }
    }

    fn pci_db(&self) -> &'static IdsDb {
        static DB: OnceLock<IdsDb> = OnceLock::new();
        DB.get_or_init(|| IdsDb::load(&self.hwdata.join("pci.ids")))
    }

    fn usb_db(&self) -> &'static IdsDb {
        static DB: OnceLock<IdsDb> = OnceLock::new();
        DB.get_or_init(|| IdsDb::load(&self.hwdata.join("usb.ids")))
    }

    pub fn iommu_enabled(&self) -> bool {
        std::fs::read_dir(self.sysfs.join("kernel/iommu_groups")).map(|mut d| d.next().is_some()).unwrap_or(false)
    }

    /// Lists PCI endpoints (bridges excluded) and USB devices (hubs excluded).
    /// `assigned` maps a device to the VM that has it.
    pub fn list(&self, assigned: &HashMap<HostDev, String>) -> HostDevices {
        HostDevices { iommu: self.iommu_enabled(), pci: self.pci(assigned), usb: self.usb(assigned) }
    }

    pub fn pci(&self, assigned: &HashMap<HostDev, String>) -> Vec<PciDevice> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(self.sysfs.join("bus/pci/devices")) else { return out };
        for e in entries.flatten() {
            let dir = e.path();
            let address = e.file_name().to_string_lossy().into_owned();
            let class = read(dir.join("class")).and_then(|c| u32::from_str_radix(c.trim_start_matches("0x"), 16).ok());
            let Some(class) = class else { continue };
            if class >> 16 == 0x06 {
                continue; // bridges stay with the host
            }
            let vendor_id = read(dir.join("vendor")).unwrap_or_default().trim_start_matches("0x").to_lowercase();
            let device_id = read(dir.join("device")).unwrap_or_default().trim_start_matches("0x").to_lowercase();
            let (vendor, name) = self.pci_db().names(&vendor_id, &device_id);
            let group = link_name(dir.join("iommu_group")).and_then(|g| g.parse::<u32>().ok());
            let group_members = group
                .and_then(|g| std::fs::read_dir(self.sysfs.join(format!("kernel/iommu_groups/{g}/devices"))).ok())
                .map(|d| {
                    let mut m: Vec<String> = d
                        .flatten()
                        .map(|x| x.file_name().to_string_lossy().into_owned())
                        .filter(|a| a != &address)
                        .collect();
                    m.sort();
                    m
                })
                .unwrap_or_default();
            out.push(PciDevice {
                assigned_to: assigned.get(&HostDev::Pci { address: address.clone() }).cloned(),
                kind: pci_kind(class),
                driver: link_name(dir.join("driver")),
                boot_vga: read(dir.join("boot_vga")).as_deref() == Some("1"),
                iommu_group: group,
                group_members,
                vendor,
                name,
                vendor_id,
                device_id,
                address,
            });
        }
        out.sort_by(|a, b| (a.kind != "gpu", &a.address).cmp(&(b.kind != "gpu", &b.address)));
        out
    }

    pub fn usb(&self, assigned: &HashMap<HostDev, String>) -> Vec<UsbDevice> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(self.sysfs.join("bus/usb/devices")) else { return out };
        for e in entries.flatten() {
            let dir = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.contains(':') {
                continue; // interfaces, not devices
            }
            let (Some(vendor_id), Some(product_id)) = (read(dir.join("idVendor")), read(dir.join("idProduct"))) else {
                continue;
            };
            if read(dir.join("bDeviceClass")).as_deref() == Some("09") {
                continue; // hubs
            }
            // HID interfaces (class 03) mean keyboard/mouse/gamepad.
            let input = std::fs::read_dir(&dir)
                .map(|d| {
                    d.flatten().any(|i| {
                        i.file_name().to_string_lossy().starts_with(&format!("{name}:"))
                            && read(i.path().join("bInterfaceClass")).as_deref() == Some("03")
                    })
                })
                .unwrap_or(false);
            let (db_vendor, db_product) = self.usb_db().names(&vendor_id, &product_id);
            out.push(UsbDevice {
                bus: read(dir.join("busnum")).and_then(|v| v.parse().ok()).unwrap_or(0),
                device: read(dir.join("devnum")).and_then(|v| v.parse().ok()).unwrap_or(0),
                manufacturer: read(dir.join("manufacturer")).or(db_vendor),
                product: read(dir.join("product")).or(db_product),
                assigned_to: assigned
                    .get(&HostDev::Usb { vendor_id: vendor_id.clone(), product_id: product_id.clone() })
                    .cloned(),
                input,
                vendor_id,
                product_id,
            });
        }
        out.sort_by_key(|d| (d.bus, d.device));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, content: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    /// Fake sysfs: a GPU + its HDMI audio in IOMMU group 1 (GPU drives the
    /// boot display), a NIC in group 2, a bridge, a USB mouse and a USB stick.
    fn fake_sysfs() -> PathBuf {
        let root = std::env::temp_dir().join(format!("makid-dev-{}", uuid::Uuid::new_v4()));
        let pci = root.join("bus/pci/devices");
        for (addr, class, vendor, device, group, boot_vga) in [
            ("0000:01:00.0", "0x030000", "0x10de", "0x2882", "1", Some("1")),
            ("0000:01:00.1", "0x040300", "0x10de", "0x22be", "1", None),
            ("0000:02:00.0", "0x020000", "0x8086", "0x15b8", "2", None),
            ("0000:00:01.0", "0x060400", "0x8086", "0x1901", "0", None),
        ] {
            let d = pci.join(addr);
            write(&d.join("class"), class);
            write(&d.join("vendor"), vendor);
            write(&d.join("device"), device);
            if let Some(b) = boot_vga {
                write(&d.join("boot_vga"), b);
            }
            let g = root.join(format!("kernel/iommu_groups/{group}/devices"));
            std::fs::create_dir_all(&g).unwrap();
            std::os::unix::fs::symlink(&d, g.join(addr)).unwrap();
            std::os::unix::fs::symlink(root.join(format!("kernel/iommu_groups/{group}")), d.join("iommu_group"))
                .unwrap();
        }
        let usb = root.join("bus/usb/devices");
        for (name, vendor, product, class, iface_class, label) in [
            ("1-1", "1532", "005c", "00", "03", "DeathAdder"),
            ("1-2", "0781", "5581", "00", "08", "Ultra"),
            ("usb1", "1d6b", "0002", "09", "09", "Root hub"),
        ] {
            let d = usb.join(name);
            write(&d.join("idVendor"), vendor);
            write(&d.join("idProduct"), product);
            write(&d.join("bDeviceClass"), class);
            write(&d.join("product"), label);
            write(&d.join("busnum"), "1");
            write(&d.join("devnum"), if name == "1-1" { "3" } else { "4" });
            write(&d.join(format!("{name}:1.0/bInterfaceClass")), iface_class);
        }
        write(
            &root.join("hwdata/pci.ids"),
            "# test\n10de  NVIDIA Corporation\n\t2882  AD107 [GeForce RTX 4060]\n\t\t1043 8900  subsys\n\
             8086  Intel Corporation\n\t15b8  Ethernet I219-V\nC 00  Unclassified\n",
        );
        root
    }

    #[test]
    fn lists_pci_and_usb_from_sysfs() {
        let root = fake_sysfs();
        let dev = Devices { sysfs: root.clone(), hwdata: root.join("hwdata") };
        let assigned = HashMap::from([(HostDev::Pci { address: "0000:02:00.0".into() }, "trabajo".to_string())]);
        let list = dev.list(&assigned);
        assert!(list.iommu);
        assert_eq!(list.pci.len(), 3, "bridges are hidden");
        let gpu = &list.pci[0];
        assert_eq!((gpu.kind, gpu.boot_vga, gpu.iommu_group), ("gpu", true, Some(1)));
        assert_eq!(gpu.name.as_deref(), Some("AD107 [GeForce RTX 4060]"));
        assert_eq!(gpu.vendor.as_deref(), Some("NVIDIA Corporation"));
        assert_eq!(gpu.group_members, vec!["0000:01:00.1"]);
        let nic = list.pci.iter().find(|d| d.address == "0000:02:00.0").unwrap();
        assert_eq!(nic.assigned_to.as_deref(), Some("trabajo"));
        assert_eq!(list.usb.len(), 2, "hubs are hidden");
        assert!(list.usb[0].input, "the mouse is flagged as an input device");
        assert!(!list.usb[1].input);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn hostdev_xml() {
        let pci = HostDev::Pci { address: "0000:01:00.1".into() };
        assert!(pci.to_xml().unwrap().contains("bus='0x01' slot='0x00' function='0x1'"));
        assert!(HostDev::Pci { address: "01:00.0".into() }.to_xml().is_none());
        assert!(HostDev::Pci { address: "0000:01:00.0'/>".into() }.to_xml().is_none());
        let usb = HostDev::Usb { vendor_id: "046d".into(), product_id: "c52b".into() };
        assert!(usb.to_xml().unwrap().contains("<vendor id='0x046d'/><product id='0xc52b'/>"));
        assert!(HostDev::Usb { vendor_id: "zz".into(), product_id: "1".into() }.to_xml().is_none());
    }
}
