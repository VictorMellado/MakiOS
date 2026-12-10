// SPDX-License-Identifier: GPL-3.0-or-later
//! Host system management: live-mode detection, disk installer and power.
//!
//! The installer itself is a shell script (`/usr/libexec/makios/install`)
//! built on Alpine's `setup-disk`; makid only validates the request, runs it
//! and exposes its progress.

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::error::{ApiError, ApiResult};

const INSTALLER: &str = "/usr/libexec/makios/install";
const MAX_LOG: usize = 64 * 1024;

#[derive(Debug, Serialize)]
pub struct SystemInfo {
    pub version: &'static str,
    pub hostname: String,
    /// Running from RAM (live ISO).
    pub live: bool,
    /// Disk installation is possible on this system.
    pub installer: bool,
    /// Power actions (reboot/poweroff) are enabled.
    pub power: bool,
    /// Booted with UEFI firmware.
    pub efi: bool,
}

#[derive(Debug, Serialize)]
pub struct Disk {
    /// Device path, e.g. `/dev/vda`.
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub model: String,
    pub removable: bool,
    /// Has mounted partitions (e.g. the live USB itself): cannot be installed to.
    pub in_use: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum InstallStatus {
    #[default]
    Idle,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct InstallState {
    pub status: InstallStatus,
    pub disk: Option<String>,
    pub log: String,
}

#[derive(Debug, Deserialize)]
pub struct InstallRequest {
    pub disk: String,
    /// Must repeat the device path, as an explicit confirmation.
    pub confirm: String,
    #[serde(default)]
    pub hostname: Option<String>,
    pub root_password: String,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PowerAction {
    Reboot,
    Poweroff,
}

pub struct System {
    power_enabled: bool,
    install: Arc<Mutex<InstallState>>,
}

fn read_trim(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// `/` mounted as tmpfs means Alpine's diskless (live) mode.
fn root_is_tmpfs() -> bool {
    std::fs::read_to_string("/proc/mounts")
        .map(|m| m.lines().any(|l| matches!(l.split_whitespace().collect::<Vec<_>>()[..], [_, "/", "tmpfs", ..])))
        .unwrap_or(false)
}

fn mounted_devices() -> Vec<String> {
    std::fs::read_to_string("/proc/mounts")
        .map(|m| {
            m.lines()
                .filter_map(|l| l.split_whitespace().next())
                .filter(|d| d.starts_with("/dev/"))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn valid_hostname(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 63
        && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !h.starts_with('-')
        && !h.ends_with('-')
}

impl System {
    pub fn new(power_enabled: bool) -> Self {
        Self { power_enabled, install: Default::default() }
    }

    pub fn info(&self) -> SystemInfo {
        let live = root_is_tmpfs();
        SystemInfo {
            version: env!("CARGO_PKG_VERSION"),
            hostname: read_trim("/proc/sys/kernel/hostname").unwrap_or_default(),
            live,
            installer: live && Path::new(INSTALLER).is_file(),
            power: self.power_enabled,
            efi: Path::new("/sys/firmware/efi").exists(),
        }
    }

    /// Whole disks suitable for installation.
    pub fn disks(&self) -> Vec<Disk> {
        let mounted = mounted_devices();
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir("/sys/block") else { return out };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if ["loop", "ram", "sr", "zram", "dm-", "md", "fd", "nbd"].iter().any(|p| name.starts_with(p))
                || (name.starts_with("mmcblk") && name.contains("boot"))
            {
                continue;
            }
            let sys = e.path();
            let sectors: u64 = read_trim(sys.join("size")).and_then(|s| s.parse().ok()).unwrap_or(0);
            if sectors == 0 {
                continue;
            }
            let path = format!("/dev/{name}");
            out.push(Disk {
                in_use: mounted.iter().any(|m| m.starts_with(&path)),
                model: read_trim(sys.join("device/model")).unwrap_or_default(),
                removable: read_trim(sys.join("removable")).as_deref() == Some("1"),
                size_bytes: sectors * 512,
                name,
                path,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn install_state(&self) -> InstallState {
        self.install.lock().unwrap().clone()
    }

    /// Starts the installer in the background.
    pub fn start_install(&self, req: InstallRequest) -> ApiResult<InstallState> {
        let info = self.info();
        if !info.installer {
            return Err(ApiError::Conflict("la instalación solo está disponible desde MakiOS live".into()));
        }
        if req.confirm != req.disk {
            return Err(ApiError::BadRequest("la confirmación no coincide con el disco elegido".into()));
        }
        let disk = self
            .disks()
            .into_iter()
            .find(|d| d.path == req.disk)
            .ok_or_else(|| ApiError::BadRequest(format!("{} no es un disco válido", req.disk)))?;
        if disk.in_use {
            return Err(ApiError::Conflict(format!("{} está en uso (¿es el medio de arranque?)", disk.path)));
        }
        if disk.size_bytes < 8 * 1024 * 1024 * 1024 {
            return Err(ApiError::BadRequest("el disco debe tener al menos 8 GiB".into()));
        }
        let hostname = req.hostname.filter(|h| !h.trim().is_empty()).unwrap_or_else(|| "makios".into());
        if !valid_hostname(&hostname) {
            return Err(ApiError::BadRequest("nombre de equipo no válido (letras, números y '-')".into()));
        }
        if req.root_password.chars().count() < 6 || req.root_password.contains(['\n', '\r', ':']) {
            return Err(ApiError::BadRequest(
                "la contraseña debe tener al menos 6 caracteres (sin ':' ni saltos de línea)".into(),
            ));
        }

        {
            let mut st = self.install.lock().unwrap();
            if st.status == InstallStatus::Running {
                return Err(ApiError::Conflict("ya hay una instalación en curso".into()));
            }
            *st = InstallState { status: InstallStatus::Running, disk: Some(disk.path.clone()), log: String::new() };
        }

        let mut child = Command::new(INSTALLER)
            .arg(&disk.path)
            .arg(&hostname)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                self.install.lock().unwrap().status = InstallStatus::Failed;
                ApiError::Internal(format!("no se pudo lanzar el instalador: {e}"))
            })?;
        tracing::warn!("instalando MakiOS en {} (se borrará el disco)", disk.path);

        let state = self.install.clone();
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let password = req.root_password;
        tokio::spawn(async move {
            // The password goes through stdin, never through argv or the log.
            let _ = stdin.write_all(format!("{password}\n").as_bytes()).await;
            drop(stdin);
            let out = tokio::spawn(collect(stdout, state.clone()));
            let err = tokio::spawn(collect(stderr, state.clone()));
            let status = child.wait().await;
            let _ = tokio::join!(out, err);
            let ok = status.as_ref().map(|s| s.success()).unwrap_or(false);
            let mut st = state.lock().unwrap();
            st.status = if ok { InstallStatus::Done } else { InstallStatus::Failed };
            tracing::info!("instalación terminada: {:?} ({status:?})", st.status);
        });
        Ok(self.install_state())
    }

    pub fn power(&self, action: PowerAction) -> ApiResult<()> {
        if !self.power_enabled {
            return Err(ApiError::Forbidden("las acciones de energía están desactivadas (MAKID_POWER=1)".into()));
        }
        if self.install_state().status == InstallStatus::Running {
            return Err(ApiError::Conflict("espera a que termine la instalación".into()));
        }
        let cmd = match action {
            PowerAction::Reboot => "reboot",
            PowerAction::Poweroff => "poweroff",
        };
        tracing::warn!("acción de energía: {cmd}");
        std::process::Command::new(cmd).spawn().map_err(|e| ApiError::Internal(format!("{cmd}: {e}")))?;
        Ok(())
    }
}

async fn collect(stream: impl AsyncRead + Unpin, state: Arc<Mutex<InstallState>>) {
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let line = clean_line(&line);
        if line.trim().is_empty() {
            continue;
        }
        let mut st = state.lock().unwrap();
        st.log.push_str(&line);
        st.log.push('\n');
        if st.log.len() > MAX_LOG {
            let cut = st.log.len() - MAX_LOG;
            let cut = (cut..st.log.len()).find(|&i| st.log.is_char_boundary(i)).unwrap_or(cut);
            st.log.drain(..cut);
        }
    }
}

/// Removes terminal control sequences (progress bars) and keeps only the
/// last carriage-return segment, so the log shows what a terminal would.
fn clean_line(raw: &str) -> String {
    let last = raw.rsplit('\r').find(|seg| !seg.trim().is_empty()).unwrap_or("");
    let mut out = String::with_capacity(last.len());
    let mut chars = last.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // CSI: ESC [ params final-byte(@..~)
            if chars.peek() == Some(&'[') {
                chars.next();
                for n in chars.by_ref() {
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_sequences_are_removed() {
        assert_eq!(clean_line("####  50%\r\u{1b}[8K#### 100%"), "#### 100%");
        assert_eq!(clean_line("\u{1b}[1;32mok\u{1b}[0m done"), "ok done");
        assert_eq!(clean_line("plain"), "plain");
    }

    #[test]
    fn hostnames() {
        assert!(valid_hostname("makios"));
        assert!(valid_hostname("pc-01"));
        for bad in ["", "-a", "a-", "a b", "a.b", "ñ"] {
            assert!(!valid_hostname(bad), "{bad}");
        }
    }

    #[test]
    fn install_is_refused_outside_live() {
        let sys = System::new(false);
        if sys.info().installer {
            return; // running on a live MakiOS: nothing to assert
        }
        let r = sys.start_install(InstallRequest {
            disk: "/dev/vda".into(),
            confirm: "/dev/vda".into(),
            hostname: None,
            root_password: "secret123".into(),
        });
        assert!(matches!(r, Err(ApiError::Conflict(_))));
        assert!(matches!(sys.power(PowerAction::Reboot), Err(ApiError::Forbidden(_))));
    }
}
