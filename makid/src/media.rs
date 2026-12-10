// SPDX-License-Identifier: GPL-3.0-or-later
//! Installation media: catalog of distributions, downloads, USB import.
//!
//! Catalog entries do not hard-code versions: the official index page is read
//! and the newest matching ISO is picked, so they keep working after releases.
//! Downloads use `curl`; progress is the size of the partial file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::error::{ApiError, ApiResult};

/// A distribution that can be downloaded from its official site.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// linux / windows / other — preselects the VM type.
    pub os: &'static str,
    pub approx_size_gb: f32,
    /// Manual instructions when there is no direct download (Windows).
    pub manual: Option<&'static str>,
    #[serde(skip)]
    index: &'static str,
    /// Regex of version directories (`22.3/`) to descend into, newest first.
    #[serde(skip)]
    version_dir: Option<&'static str>,
    /// Path appended after the version directory.
    #[serde(skip)]
    subpath: &'static str,
    /// Regex of the ISO file name.
    #[serde(skip)]
    file: &'static str,
}

pub const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        id: "ubuntu",
        name: "Ubuntu Desktop (LTS)",
        description: "La distribución Linux más popular, con escritorio GNOME.",
        os: "linux",
        approx_size_gb: 6.5,
        manual: None,
        index: "https://releases.ubuntu.com/26.04/",
        version_dir: None,
        subpath: "",
        file: r"ubuntu-26\.04(\.[0-9]+)?-desktop-amd64\.iso",
    },
    CatalogEntry {
        id: "fedora",
        name: "Fedora Workstation",
        description: "Linux moderno con GNOME, patrocinado por Red Hat.",
        os: "linux",
        approx_size_gb: 2.6,
        manual: None,
        index: "https://dl.fedoraproject.org/pub/fedora/linux/releases/",
        version_dir: Some(r"[0-9]+"),
        subpath: "Workstation/x86_64/iso/",
        file: r"Fedora-Workstation-Live-[0-9]+-[0-9.]+\.x86_64\.iso",
    },
    CatalogEntry {
        id: "mint",
        name: "Linux Mint Cinnamon",
        description: "Sencilla y cómoda para quien viene de Windows.",
        os: "linux",
        approx_size_gb: 3.0,
        manual: None,
        index: "https://mirrors.edge.kernel.org/linuxmint/stable/",
        version_dir: Some(r"[0-9]+(\.[0-9]+)?"),
        subpath: "",
        file: r"linuxmint-[0-9.]+-cinnamon-64bit\.iso",
    },
    CatalogEntry {
        id: "debian",
        name: "Debian (instalador por red)",
        description: "Estable y ligera; descarga el resto durante la instalación.",
        os: "linux",
        approx_size_gb: 0.8,
        manual: None,
        index: "https://cdimage.debian.org/debian-cd/current/amd64/iso-cd/",
        version_dir: None,
        subpath: "",
        file: r"debian-[0-9]+\.[0-9]+\.[0-9]+-amd64-netinst\.iso",
    },
    CatalogEntry {
        id: "arch",
        name: "Arch Linux",
        description: "Para usuarios avanzados; instalación manual.",
        os: "linux",
        approx_size_gb: 1.3,
        manual: None,
        index: "https://geo.mirror.pkgbuild.com/iso/latest/",
        version_dir: None,
        subpath: "",
        file: r"archlinux-[0-9]{4}\.[0-9]{2}\.[0-9]{2}-x86_64\.iso",
    },
    CatalogEntry {
        id: "alpine",
        name: "Alpine Linux",
        description: "Mínima (la base de MakiOS); ideal para servidores ligeros.",
        os: "linux",
        approx_size_gb: 0.4,
        manual: None,
        index: "https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/x86_64/",
        version_dir: None,
        subpath: "",
        file: r"alpine-standard-[0-9]+\.[0-9]+\.[0-9]+-x86_64\.iso",
    },
    CatalogEntry {
        id: "windows",
        name: "Windows 11",
        description: "Microsoft no ofrece un enlace de descarga directo y estable.",
        os: "windows",
        approx_size_gb: 6.0,
        manual: Some(
            "Descarga la ISO en microsoft.com/software-download/windows11 (desde otro equipo o pegando aquí \
             el enlace temporal que te da la web en «Desde URL») y, si la tienes en un USB, usa «Desde USB».",
        ),
        index: "",
        version_dir: None,
        subpath: "",
        file: "",
    },
];

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TransferStatus {
    Resolving,
    Downloading,
    Copying,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
pub struct Transfer {
    pub id: String,
    pub name: String,
    pub source: String,
    pub status: TransferStatus,
    pub total_bytes: Option<u64>,
    pub done_bytes: u64,
    pub error: Option<String>,
    #[serde(skip)]
    part: Option<PathBuf>,
    #[serde(skip)]
    pid: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct DownloadRequest {
    pub catalog_id: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsbIso {
    pub device: String,
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
}

pub struct MediaManager {
    iso_dir: PathBuf,
    transfers: Arc<Mutex<Vec<Transfer>>>,
}

/// Natural-order key: digit runs compare as numbers, the rest as text, so
/// `22.10` > `22.3` and `26.04.1-desktop` > `26.04-desktop` ('.' > '-').
fn version_key(s: &str) -> Vec<(u8, u64, String)> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        let digit = c.is_ascii_digit();
        let mut run = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_ascii_digit() != digit {
                break;
            }
            run.push(c);
            chars.next();
        }
        out.push(if digit { (1, run.parse().unwrap_or(0), String::new()) } else { (0, 0, run) });
    }
    out
}

/// Newest match of `pattern` among the links of an index page.
pub fn newest_match(html: &str, pattern: &str, dirs: bool) -> Option<String> {
    let re = Regex::new(&format!(r#"href="(?:\./)?({pattern}){}""#, if dirs { "/" } else { "" })).ok()?;
    re.captures_iter(html).filter_map(|c| c.get(1).map(|m| m.as_str().to_string())).max_by_key(|v| version_key(v))
}

fn curl_text(url: &str) -> ApiResult<String> {
    let out = Command::new("curl")
        .args(["-sSL", "--fail", "--max-time", "30", url])
        .output()
        .map_err(|e| ApiError::Internal(format!("no se pudo ejecutar curl: {e}")))?;
    if !out.status.success() {
        return Err(ApiError::Libvirt(format!(
            "no se pudo leer {url}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Final size of a download (Content-Length after redirects), if announced.
fn remote_size(url: &str) -> Option<u64> {
    let out = Command::new("curl").args(["-sSIL", "--max-time", "30", url]).output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .filter_map(|(_, v)| v.trim().parse().ok())
        .last()
}

pub fn resolve(entry: &CatalogEntry) -> ApiResult<String> {
    if entry.manual.is_some() {
        return Err(ApiError::BadRequest(entry.manual.unwrap_or_default().into()));
    }
    let mut base = entry.index.to_string();
    if let Some(dir_re) = entry.version_dir {
        let v = newest_match(&curl_text(&base)?, dir_re, true)
            .ok_or_else(|| ApiError::Libvirt(format!("no se encontró ninguna versión en {base}")))?;
        base = format!("{base}{v}/{}", entry.subpath);
    }
    let file = newest_match(&curl_text(&base)?, entry.file, false)
        .ok_or_else(|| ApiError::Libvirt(format!("no se encontró la ISO en {base}")))?;
    Ok(format!("{base}{file}"))
}

/// Free bytes on the filesystem holding `path`.
fn free_bytes(path: &Path) -> Option<u64> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: statvfs fills the struct we pass; the path is a valid C string.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(c.as_ptr(), &mut st) == 0).then(|| st.f_bavail as u64 * st.f_frsize as u64)
    }
}

/// Safe file name for an ISO taken from a URL or a path.
fn iso_name(from: &str) -> ApiResult<String> {
    let last = from.split(['?', '#']).next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
    let name: String =
        last.chars().map(|c| if c.is_ascii_alphanumeric() || "._-+".contains(c) { c } else { '_' }).collect();
    if name.is_empty() || name.starts_with('.') {
        return Err(ApiError::BadRequest("no se puede deducir el nombre del archivo".into()));
    }
    Ok(if name.to_ascii_lowercase().ends_with(".iso") || name.to_ascii_lowercase().ends_with(".img") {
        name
    } else {
        format!("{name}.iso")
    })
}

impl MediaManager {
    pub fn new(iso_dir: PathBuf) -> Self {
        Self { iso_dir, transfers: Arc::default() }
    }

    pub fn transfers(&self) -> Vec<Transfer> {
        let mut list = self.transfers.lock().unwrap().clone();
        for t in &mut list {
            if matches!(t.status, TransferStatus::Downloading | TransferStatus::Copying) {
                if let Some(p) = &t.part {
                    t.done_bytes = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                }
            }
        }
        list
    }

    fn update(transfers: &Arc<Mutex<Vec<Transfer>>>, id: &str, f: impl FnOnce(&mut Transfer)) {
        if let Some(t) = transfers.lock().unwrap().iter_mut().find(|t| t.id == id) {
            f(t);
        }
    }

    fn finish(transfers: &Arc<Mutex<Vec<Transfer>>>, id: &str, result: Result<u64, String>) {
        Self::update(transfers, id, |t| {
            if t.status == TransferStatus::Cancelled {
                return;
            }
            match result {
                Ok(size) => {
                    t.status = TransferStatus::Done;
                    t.done_bytes = size;
                    t.total_bytes = Some(size);
                }
                Err(e) => {
                    t.status = TransferStatus::Failed;
                    t.error = Some(e);
                }
            }
            t.pid = None;
        });
    }

    fn check_target(&self, name: &str, size: Option<u64>) -> Result<(PathBuf, PathBuf), String> {
        std::fs::create_dir_all(&self.iso_dir).map_err(|e| e.to_string())?;
        let dest = self.iso_dir.join(name);
        if dest.exists() {
            return Err(format!("ya existe {name}"));
        }
        if let (Some(size), Some(free)) = (size, free_bytes(&self.iso_dir)) {
            if size + 256 * 1024 * 1024 > free {
                return Err(format!(
                    "no hay espacio: hacen falta {:.1} GB y quedan {:.1} GB",
                    size as f64 / 1e9,
                    free as f64 / 1e9
                ));
            }
        }
        Ok((dest.clone(), dest.with_extension("part")))
    }

    /// Starts downloading a catalog entry or a URL in the background.
    pub fn download(&self, req: DownloadRequest) -> ApiResult<Transfer> {
        let (label, entry, url) = match (&req.catalog_id, &req.url) {
            (Some(id), _) => {
                let e = CATALOG
                    .iter()
                    .find(|e| e.id == id)
                    .ok_or_else(|| ApiError::NotFound(format!("«{id}» no está en el catálogo")))?;
                if let Some(m) = e.manual {
                    return Err(ApiError::BadRequest(m.into()));
                }
                (e.name.to_string(), Some(e.clone()), None)
            }
            (None, Some(url)) => {
                let url = url.trim().to_string();
                if !(url.starts_with("https://") || url.starts_with("http://")) || url.chars().any(char::is_whitespace)
                {
                    return Err(ApiError::BadRequest("la URL debe empezar por http:// o https://".into()));
                }
                (iso_name(&url)?, None, Some(url))
            }
            (None, None) => return Err(ApiError::BadRequest("indica una entrada del catálogo o una URL".into())),
        };
        let t = Transfer {
            id: uuid::Uuid::new_v4().to_string(),
            name: label,
            source: url.clone().unwrap_or_default(),
            status: TransferStatus::Resolving,
            total_bytes: None,
            done_bytes: 0,
            error: None,
            part: None,
            pid: None,
        };
        self.transfers.lock().unwrap().push(t.clone());

        let transfers = self.transfers.clone();
        let iso_dir = self.iso_dir.clone();
        let id = t.id.clone();
        std::thread::spawn(move || {
            let mgr = MediaManager { iso_dir, transfers: transfers.clone() };
            let result = (|| -> Result<u64, String> {
                let url = match (entry, url) {
                    (Some(e), _) => resolve(&e).map_err(|e| e.to_string())?,
                    (None, Some(u)) => u,
                    _ => unreachable!(),
                };
                let name = iso_name(&url).map_err(|e| e.to_string())?;
                let size = remote_size(&url);
                let (dest, part) = mgr.check_target(&name, size)?;
                let child = Command::new("curl")
                    .args(["-sSL", "--fail", "--retry", "3", "-o"])
                    .arg(&part)
                    .arg(&url)
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| format!("no se pudo ejecutar curl: {e}"))?;
                Self::update(&transfers, &id, |t| {
                    t.status = TransferStatus::Downloading;
                    t.source = url.clone();
                    t.name = name.clone();
                    t.total_bytes = size;
                    t.part = Some(part.clone());
                    t.pid = Some(child.id());
                });
                let out = child.wait_with_output().map_err(|e| e.to_string())?;
                if !out.status.success() {
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("la descarga falló: {}", String::from_utf8_lossy(&out.stderr).trim()));
                }
                std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
                Ok(std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0))
            })();
            if let Err(e) = &result {
                tracing::warn!("descarga {id}: {e}");
            }
            Self::finish(&transfers, &id, result);
        });
        Ok(t)
    }

    /// Copies an ISO found on a USB drive into the ISO directory.
    pub fn import(&self, source: &str, usb: &[UsbIso]) -> ApiResult<Transfer> {
        let iso = usb
            .iter()
            .find(|u| u.path == source)
            .ok_or_else(|| ApiError::NotFound("esa ISO ya no está en el USB".into()))?
            .clone();
        let name = iso_name(&iso.path)?;
        let (dest, part) = self.check_target(&name, Some(iso.size_bytes)).map_err(ApiError::Conflict)?;
        let t = Transfer {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.clone(),
            source: iso.path.clone(),
            status: TransferStatus::Copying,
            total_bytes: Some(iso.size_bytes),
            done_bytes: 0,
            error: None,
            part: Some(part.clone()),
            pid: None,
        };
        self.transfers.lock().unwrap().push(t.clone());
        let transfers = self.transfers.clone();
        let id = t.id.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<u64, String> {
                let mut src = std::fs::File::open(&iso.path).map_err(|e| e.to_string())?;
                let mut dst = std::fs::File::create(&part).map_err(|e| e.to_string())?;
                let n = std::io::copy(&mut src, &mut dst).map_err(|e| e.to_string());
                if n.is_err()
                    || transfers.lock().unwrap().iter().any(|t| t.id == id && t.status == TransferStatus::Cancelled)
                {
                    let _ = std::fs::remove_file(&part);
                    return n.and(Err("cancelada".into()));
                }
                dst.sync_all().map_err(|e| e.to_string())?;
                std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
                n
            })();
            Self::finish(&transfers, &id, result);
        });
        Ok(t)
    }

    pub fn cancel(&self, id: &str) -> ApiResult<()> {
        let mut list = self.transfers.lock().unwrap();
        let t = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ApiError::NotFound("transferencia desconocida".into()))?;
        if let Some(pid) = t.pid.take() {
            // SAFETY: plain kill(2) on the curl child we spawned.
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
        }
        if let Some(p) = &t.part {
            let _ = std::fs::remove_file(p);
        }
        t.status = TransferStatus::Cancelled;
        Ok(())
    }

    /// Forgets finished transfers.
    pub fn clear(&self) {
        self.transfers.lock().unwrap().retain(|t| {
            matches!(t.status, TransferStatus::Resolving | TransferStatus::Downloading | TransferStatus::Copying)
        });
    }

    /// Deletes an ISO from the ISO directory (`in_use` lists ISOs inserted in VMs).
    pub fn delete(&self, path: &str, in_use: &HashMap<String, String>) -> ApiResult<()> {
        let p = Path::new(path);
        if p.parent() != Some(self.iso_dir.as_path()) || p.extension().is_none() {
            return Err(ApiError::BadRequest("solo se pueden borrar ISOs de la carpeta de imágenes".into()));
        }
        if let Some(vm) = in_use.get(path) {
            return Err(ApiError::Conflict(format!("la ISO está insertada en «{vm}»: expúlsala primero")));
        }
        std::fs::remove_file(p).map_err(|e| ApiError::NotFound(e.to_string()))?;
        Ok(())
    }
}

// ---- USB drives -------------------------------------------------------------

const USB_MOUNTS: &str = "/run/makios/usb";

fn mounts() -> Vec<(String, String)> {
    std::fs::read_to_string("/proc/mounts")
        .map(|m| {
            m.lines()
                .filter_map(|l| {
                    let mut it = l.split_whitespace();
                    Some((it.next()?.to_string(), it.next()?.replace("\\040", " ")))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Partitions of USB / removable disks.
fn usb_partitions() -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/block") else { return out };
    for e in entries.flatten() {
        let disk = e.file_name().to_string_lossy().into_owned();
        let sys = e.path();
        let removable = std::fs::read_to_string(sys.join("removable")).map(|s| s.trim() == "1").unwrap_or(false);
        let on_usb = std::fs::canonicalize(&sys).map(|p| p.to_string_lossy().contains("/usb")).unwrap_or(false);
        if !(removable || on_usb) || disk.starts_with("sr") || disk.starts_with("loop") {
            continue;
        }
        let parts: Vec<String> = std::fs::read_dir(&sys)
            .map(|d| {
                d.flatten()
                    .map(|p| p.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with(&disk) && Path::new(&format!("/sys/block/{disk}/{n}/partition")).exists())
                    .collect()
            })
            .unwrap_or_default();
        if parts.is_empty() {
            out.push(format!("/dev/{disk}"));
        } else {
            out.extend(parts.into_iter().map(|p| format!("/dev/{p}")));
        }
    }
    out.sort();
    out
}

fn find_isos(dir: &Path, depth: u32, device: &str, out: &mut Vec<UsbIso>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() && depth > 0 {
            find_isos(&p, depth - 1, device, out);
        } else if meta.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("iso")) {
            out.push(UsbIso {
                device: device.to_string(),
                name: e.file_name().to_string_lossy().into_owned(),
                path: p.to_string_lossy().into_owned(),
                size_bytes: meta.len(),
            });
        }
    }
}

/// ISOs on USB drives. Unmounted partitions are mounted read-only under
/// /run/makios/usb. `MAKID_USB_DIRS` (comma separated) replaces the scan with
/// fixed directories (development / tests).
pub fn usb_isos() -> Vec<UsbIso> {
    let mut out = Vec::new();
    if let Ok(dirs) = std::env::var("MAKID_USB_DIRS") {
        for d in dirs.split(',').filter(|d| !d.is_empty()) {
            find_isos(Path::new(d), 3, d, &mut out);
        }
        return out;
    }
    let mounted = mounts();
    for dev in usb_partitions() {
        let mp = match mounted.iter().find(|(d, _)| d == &dev) {
            Some((_, mp)) => PathBuf::from(mp),
            None => {
                let mp = Path::new(USB_MOUNTS).join(dev.trim_start_matches("/dev/"));
                let _ = std::fs::create_dir_all(&mp);
                let ok =
                    Command::new("mount").args(["-o", "ro"]).arg(&dev).arg(&mp).status().is_ok_and(|s| s.success());
                if !ok {
                    let _ = std::fs::remove_dir(&mp);
                    continue;
                }
                mp
            }
        };
        find_isos(&mp, 3, &dev, &mut out);
    }
    out
}

/// Unmounts what `usb_isos` mounted so the drives can be removed.
pub fn usb_eject() {
    for (_, mp) in mounts().into_iter().filter(|(_, mp)| mp.starts_with(USB_MOUNTS)) {
        let _ = Command::new("umount").arg(&mp).status();
        let _ = std::fs::remove_dir(&mp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_newest_versions() {
        let html = r#"<a href="22/">22/</a> <a href="22.2/">22.2/</a> <a href="22.10/">x</a> <a href="21.3/">"#;
        assert_eq!(newest_match(html, r"[0-9]+(\.[0-9]+)?", true).as_deref(), Some("22.10"));
        let files = r#"<a href="ubuntu-26.04-desktop-amd64.iso"> <a href="ubuntu-26.04.1-desktop-amd64.iso">
                       <a href="./ubuntu-26.04.1-desktop-amd64.iso.zsync">"#;
        assert_eq!(
            newest_match(files, r"ubuntu-26\.04(\.[0-9]+)?-desktop-amd64\.iso", false).as_deref(),
            Some("ubuntu-26.04.1-desktop-amd64.iso")
        );
        assert!(newest_match("nothing", "x", false).is_none());
    }

    #[test]
    fn iso_names_are_sanitised() {
        assert_eq!(
            iso_name("https://x.org/a/Win11_25H2_Spanish_x64.iso?t=1&e=2").unwrap(),
            "Win11_25H2_Spanish_x64.iso"
        );
        assert_eq!(iso_name("https://x.org/download/file name").unwrap(), "file_name.iso");
        assert!(iso_name("https://x.org/").is_err());
        assert!(iso_name("https://x.org/.hidden").is_err());
    }

    #[test]
    fn catalog_patterns_compile() {
        for e in CATALOG.iter().filter(|e| e.manual.is_none()) {
            assert!(Regex::new(e.file).is_ok(), "{}", e.id);
            if let Some(v) = e.version_dir {
                assert!(Regex::new(v).is_ok(), "{}", e.id);
            }
        }
    }

    #[test]
    fn usb_scan_and_import() {
        let root = std::env::temp_dir().join(format!("makid-media-{}", uuid::Uuid::new_v4()));
        let usb = root.join("usb/isos");
        std::fs::create_dir_all(&usb).unwrap();
        std::fs::write(usb.join("Win11.iso"), vec![7u8; 4096]).unwrap();
        std::fs::write(usb.join("notes.txt"), b"x").unwrap();
        let mut found = Vec::new();
        find_isos(&root.join("usb"), 3, "/dev/sdz1", &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].size_bytes, 4096);

        let mgr = MediaManager::new(root.join("isos"));
        let t = mgr.import(&found[0].path, &found).unwrap();
        for _ in 0..100 {
            if mgr.transfers().iter().any(|x| x.id == t.id && x.status == TransferStatus::Done) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(std::fs::read(root.join("isos/Win11.iso")).unwrap().len(), 4096);
        assert!(mgr.import(&found[0].path, &found).is_err(), "no overwriting");
        let in_use = HashMap::from([(root.join("isos/Win11.iso").to_string_lossy().into_owned(), "w".to_string())]);
        assert!(matches!(
            mgr.delete(&root.join("isos/Win11.iso").to_string_lossy(), &in_use),
            Err(ApiError::Conflict(_))
        ));
        mgr.delete(&root.join("isos/Win11.iso").to_string_lossy(), &HashMap::new()).unwrap();
        assert!(mgr.delete("/etc/passwd", &HashMap::new()).is_err());
        let _ = std::fs::remove_dir_all(root);
    }
}
