// SPDX-License-Identifier: GPL-3.0-or-later
//! Generation and parsing of libvirt domain XML.

use serde::{Deserialize, Serialize};

use crate::devices::HostDev;

/// XML namespace for MakiOS metadata stored inside each domain definition.
pub const MAKI_NS: &str = "https://makios.dev/xmlns/vm/1.0";

/// Guest operating-system family; selects sensible device defaults.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum OsFamily {
    #[default]
    Linux,
    Windows,
    Other,
}

impl OsFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Other => "other",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "windows" => Self::Windows,
            "other" => Self::Other,
            _ => Self::Linux,
        }
    }
}

/// How the VM gets network access.
#[derive(Debug, Clone)]
pub enum NetworkMode {
    /// A libvirt virtual network (normally `default`, NAT).
    Libvirt(String),
    /// QEMU user-mode networking (no host configuration needed).
    User,
}

/// Everything needed to render a new domain definition.
#[derive(Debug, Clone)]
pub struct DomainSpec {
    pub name: String,
    pub uuid: String,
    pub os: OsFamily,
    pub vcpus: u32,
    pub memory_mib: u64,
    pub disk_path: String,
    pub iso_path: Option<String>,
    pub network: NetworkMode,
    /// `kvm` when hardware acceleration is available, `qemu` otherwise.
    pub domain_type: &'static str,
    /// Boot with UEFI (OVMF) instead of SeaBIOS.
    pub uefi: bool,
    /// Enable Secure Boot (requires `uefi`).
    pub secure_boot: bool,
    /// Attach an emulated TPM 2.0 (swtpm).
    pub tpm: bool,
}

/// Escapes a string for use in XML text or attribute values.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Renders the libvirt domain XML for a new VM.
pub fn render_domain(spec: &DomainSpec) -> String {
    let windows = spec.os == OsFamily::Windows;
    // Windows has no virtio drivers out of the box: use SATA disk and e1000e NIC.
    let (disk_bus, disk_dev) = if windows { ("sata", "sda") } else { ("virtio", "vda") };
    let nic_model = if windows { "e1000e" } else { "virtio" };
    // virtio-vga for every OS: VGA-compatible (installers work as-is) and, with
    // the guest driver (Linux built-in, Windows virtio-win), lets the guest
    // follow the size of its MakiOS window. "other" keeps plain VGA for safety.
    let video = if spec.os == OsFamily::Other { "vga" } else { "virtio" };
    let cpu =
        if spec.domain_type == "kvm" { "<cpu mode='host-passthrough' check='none' migratable='on'/>" } else { "" };
    let clock = if windows {
        "<clock offset='localtime'><timer name='rtc' tickpolicy='catchup'/><timer name='pit' tickpolicy='delay'/>\
         <timer name='hpet' present='no'/><timer name='hypervclock' present='yes'/></clock>"
    } else {
        "<clock offset='utc'><timer name='rtc' tickpolicy='catchup'/><timer name='pit' tickpolicy='delay'/>\
         <timer name='hpet' present='no'/></clock>"
    };
    let (os_open, firmware, smm) = if spec.uefi {
        let sb = if spec.secure_boot { "yes" } else { "no" };
        (
            "<os firmware='efi'>",
            format!(
                "<firmware><feature enabled='{sb}' name='secure-boot'/></firmware>\
                 <loader secure='{sb}'/>"
            ),
            if spec.secure_boot { "<smm state='on'/>" } else { "" },
        )
    } else {
        ("<os>", String::new(), "")
    };
    let tpm = if spec.tpm { "<tpm model='tpm-crb'><backend type='emulator' version='2.0'/></tpm>" } else { "" };
    let hyperv = if windows && spec.domain_type == "kvm" {
        "<hyperv mode='custom'><relaxed state='on'/><vapic state='on'/><spinlocks state='on' retries='8191'/>\
         <vpindex state='on'/><synic state='on'/><stimer state='on'/></hyperv>"
    } else {
        ""
    };

    let cdrom = match &spec.iso_path {
        Some(iso) => format!(
            "<disk type='file' device='cdrom'><driver name='qemu' type='raw'/><source file='{}'/>\
             <target dev='{}' bus='sata'/><readonly/></disk>",
            escape(iso),
            if windows { "sdb" } else { "sda" }
        ),
        None => String::new(),
    };
    let boot = if spec.iso_path.is_some() { "<boot dev='cdrom'/><boot dev='hd'/>" } else { "<boot dev='hd'/>" };
    let iface = match &spec.network {
        NetworkMode::Libvirt(net) => format!(
            "<interface type='network'><source network='{}'/><model type='{nic_model}'/></interface>",
            escape(net)
        ),
        NetworkMode::User => format!("<interface type='user'><model type='{nic_model}'/></interface>"),
    };

    format!(
        r#"<domain type='{dtype}'>
  <name>{name}</name>
  <uuid>{uuid}</uuid>
  <metadata>
    <maki:vm xmlns:maki='{ns}'>
      <maki:os>{os}</maki:os>
    </maki:vm>
  </metadata>
  <memory unit='MiB'>{mem}</memory>
  <currentMemory unit='MiB'>{mem}</currentMemory>
  <vcpu placement='static'>{vcpus}</vcpu>
  {os_open}
    <type arch='x86_64' machine='q35'>hvm</type>
    {firmware}
    {boot}
  </os>
  <features><acpi/><apic/>{smm}{hyperv}</features>
  {cpu}
  {clock}
  <on_poweroff>destroy</on_poweroff>
  <on_reboot>restart</on_reboot>
  <on_crash>destroy</on_crash>
  <pm><suspend-to-mem enabled='no'/><suspend-to-disk enabled='no'/></pm>
  <devices>
    <disk type='file' device='disk'>
      <driver name='qemu' type='qcow2' discard='unmap'/>
      <source file='{disk}'/>
      <target dev='{disk_dev}' bus='{disk_bus}'/>
    </disk>
    {cdrom}
    <controller type='usb' model='qemu-xhci' ports='15'/>
    {iface}
    <input type='tablet' bus='usb'/>
    <graphics type='vnc' port='-1' autoport='yes' listen='127.0.0.1'>
      <listen type='address' address='127.0.0.1'/>
    </graphics>
    <video><model type='{video}'/></video>
    {tpm}
    <memballoon model='virtio'/>
    <rng model='virtio'><backend model='random'>/dev/urandom</backend></rng>
  </devices>
</domain>"#,
        dtype = spec.domain_type,
        name = escape(&spec.name),
        uuid = spec.uuid,
        ns = MAKI_NS,
        os = spec.os.as_str(),
        mem = spec.memory_mib,
        vcpus = spec.vcpus,
        disk = escape(&spec.disk_path),
    )
}

// ---- text-level XML editing ------------------------------------------------
// libvirt XML is edited as text so everything we do not touch is kept verbatim.

/// Byte range of the first `<tag ...>...</tag>` or `<tag .../>` element.
pub fn element_range(doc: &str, tag: &str) -> Option<(usize, usize)> {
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

pub fn replace_element(doc: &mut String, tag: &str, new: &str) -> bool {
    match element_range(doc, tag) {
        Some((a, b)) => {
            doc.replace_range(a..b, new);
            true
        }
        None => false,
    }
}

pub fn insert_after(doc: &mut String, anchor: &str, new: &str) -> bool {
    match doc.find(anchor) {
        Some(p) => {
            doc.insert_str(p + anchor.len(), new);
            true
        }
        None => false,
    }
}

/// Facts extracted from an existing domain's XML.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DomainXmlInfo {
    pub os: OsFamily,
    pub disks: Vec<DiskInfo>,
    pub graphics: Option<GraphicsInfo>,
    /// Host devices passed through to the VM.
    pub hostdevs: Vec<HostDev>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiskInfo {
    /// `disk` or `cdrom`.
    pub device: String,
    pub target: String,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphicsInfo {
    /// `vnc` or `spice`.
    pub kind: String,
    pub listen: String,
    /// Port; only known while the VM is running.
    pub port: Option<u16>,
}

/// Parses the relevant parts of a domain XML document.
pub fn parse_domain(xml: &str) -> Result<DomainXmlInfo, roxmltree::Error> {
    let doc = roxmltree::Document::parse(xml)?;
    let root = doc.root_element();
    let mut info = DomainXmlInfo::default();

    if let Some(os) = root.descendants().find(|n| n.has_tag_name((MAKI_NS, "os"))).and_then(|n| n.text()) {
        info.os = OsFamily::parse(os.trim());
    }

    if let Some(devices) = root.children().find(|n| n.has_tag_name("devices")) {
        for disk in devices.children().filter(|n| n.has_tag_name("disk")) {
            let child_attr = |tag: &str, attr: &str| {
                disk.children().find(|n| n.has_tag_name(tag)).and_then(|n| n.attribute(attr)).map(str::to_string)
            };
            info.disks.push(DiskInfo {
                device: disk.attribute("device").unwrap_or("disk").to_string(),
                target: child_attr("target", "dev").unwrap_or_default(),
                source: child_attr("source", "file").or_else(|| child_attr("source", "dev")),
            });
        }
        for h in devices.children().filter(|n| n.has_tag_name("hostdev")) {
            let Some(src) = h.children().find(|n| n.has_tag_name("source")) else { continue };
            let child = |tag: &str| src.children().find(|n| n.has_tag_name(tag));
            let hex = |v: Option<&str>, width: usize| {
                v.map(|v| format!("{:0width$x}", u32::from_str_radix(v.trim_start_matches("0x"), 16).unwrap_or(0)))
            };
            match h.attribute("type") {
                Some("pci") => {
                    if let Some(a) = child("address") {
                        if let (Some(d), Some(b), Some(s), Some(f)) = (
                            hex(a.attribute("domain"), 4),
                            hex(a.attribute("bus"), 2),
                            hex(a.attribute("slot"), 2),
                            hex(a.attribute("function"), 1),
                        ) {
                            info.hostdevs.push(HostDev::Pci { address: format!("{d}:{b}:{s}.{f}") });
                        }
                    }
                }
                Some("usb") => {
                    if let (Some(v), Some(p)) = (
                        hex(child("vendor").and_then(|n| n.attribute("id")), 4),
                        hex(child("product").and_then(|n| n.attribute("id")), 4),
                    ) {
                        info.hostdevs.push(HostDev::Usb { vendor_id: v, product_id: p });
                    }
                }
                _ => {}
            }
        }
        if let Some(g) = devices
            .children()
            .find(|n| n.has_tag_name("graphics") && matches!(n.attribute("type"), Some("vnc" | "spice")))
        {
            let port = g.attribute("port").and_then(|p| p.parse::<i32>().ok()).filter(|p| *p > 0);
            info.graphics = Some(GraphicsInfo {
                kind: g.attribute("type").unwrap_or_default().to_string(),
                listen: g.attribute("listen").unwrap_or("127.0.0.1").to_string(),
                port: port.map(|p| p as u16),
            });
        }
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(os: OsFamily) -> DomainSpec {
        DomainSpec {
            name: "test<&>".into(),
            uuid: "6f1c1c6e-0000-4000-8000-000000000000".into(),
            os,
            vcpus: 2,
            memory_mib: 2048,
            disk_path: "/var/lib/libvirt/images/test.qcow2".into(),
            iso_path: Some("/isos/alpine.iso".into()),
            network: NetworkMode::Libvirt("default".into()),
            domain_type: "kvm",
            uefi: os == OsFamily::Windows,
            secure_boot: os == OsFamily::Windows,
            tpm: os == OsFamily::Windows,
        }
    }

    #[test]
    fn rendered_xml_is_well_formed_and_round_trips() {
        for os in [OsFamily::Linux, OsFamily::Windows, OsFamily::Other] {
            let xml = render_domain(&spec(os));
            let info = parse_domain(&xml).expect("well-formed XML");
            assert_eq!(info.os, os);
            assert_eq!(info.disks.len(), 2);
            assert_eq!(info.disks[0].source.as_deref(), Some("/var/lib/libvirt/images/test.qcow2"));
            assert_eq!(info.disks[1].device, "cdrom");
            let g = info.graphics.expect("graphics");
            assert_eq!(g.kind, "vnc");
            assert_eq!(g.port, None);
        }
    }

    #[test]
    fn name_is_escaped() {
        let xml = render_domain(&spec(OsFamily::Linux));
        assert!(xml.contains("<name>test&lt;&amp;&gt;</name>"));
    }

    #[test]
    fn hostdevs_are_parsed() {
        let xml = "<domain><devices>\
            <hostdev mode='subsystem' type='pci' managed='yes'><source>\
            <address domain='0x0000' bus='0x01' slot='0x00' function='0x1'/></source></hostdev>\
            <hostdev mode='subsystem' type='usb' managed='yes'><source>\
            <vendor id='0x046d'/><product id='0xc52b'/></source></hostdev></devices></domain>";
        let h = parse_domain(xml).unwrap().hostdevs;
        assert_eq!(h[0], HostDev::Pci { address: "0000:01:00.1".into() });
        assert_eq!(h[1], HostDev::Usb { vendor_id: "046d".into(), product_id: "c52b".into() });
        // Round trip through our own generator.
        let again = format!("<domain><devices>{}</devices></domain>", h[0].to_xml().unwrap());
        assert_eq!(parse_domain(&again).unwrap().hostdevs[0], h[0]);
    }

    #[test]
    fn running_vnc_port_is_parsed() {
        let xml =
            "<domain><devices><graphics type='vnc' port='5901' autoport='yes' listen='127.0.0.1'/></devices></domain>";
        assert_eq!(parse_domain(xml).unwrap().graphics.unwrap().port, Some(5901));
    }
}
