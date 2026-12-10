// SPDX-License-Identifier: GPL-3.0-or-later
//! Runtime configuration, read from environment variables.

use std::net::SocketAddr;
use std::path::PathBuf;

/// Daemon configuration.
#[derive(Debug, Clone)]
pub struct Config {
    /// Address the HTTP API listens on.
    pub listen: SocketAddr,
    /// libvirt connection URI.
    pub libvirt_uri: String,
    /// Directory with the built UI (`index.html`), served at `/`.
    pub ui_dir: Option<PathBuf>,
    /// Directories scanned for installation media (`*.iso`).
    pub iso_dirs: Vec<PathBuf>,
    /// Name of the libvirt storage pool used for VM disks.
    pub storage_pool: String,
    /// Path backing the storage pool when MakiOS has to create it.
    pub storage_path: PathBuf,
    /// Hostnames accepted in the `Host` header (DNS-rebinding protection).
    pub allowed_hosts: Vec<String>,
    /// Directory for MakiOS state (session preferences, ...).
    pub state_dir: PathBuf,
    /// Allow reboot/poweroff of the host from the UI (real MakiOS installs).
    pub power: bool,
}

impl Config {
    /// Builds the configuration from `MAKID_*` environment variables.
    pub fn from_env() -> anyhow::Result<Self> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let list = |v: String| -> Vec<String> {
            v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
        };

        let listen = var("MAKID_LISTEN").unwrap_or_else(|| "127.0.0.1:7878".into()).parse()?;
        Ok(Self {
            listen,
            libvirt_uri: var("MAKID_LIBVIRT_URI").unwrap_or_else(|| "qemu:///system".into()),
            ui_dir: var("MAKID_UI_DIR").map(PathBuf::from),
            iso_dirs: list(var("MAKID_ISO_DIRS").unwrap_or_else(|| "/var/lib/libvirt/isos".into()))
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            storage_pool: var("MAKID_STORAGE_POOL").unwrap_or_else(|| "default".into()),
            storage_path: var("MAKID_STORAGE_PATH").unwrap_or_else(|| "/var/lib/libvirt/images".into()).into(),
            power: var("MAKID_POWER").as_deref() == Some("1"),
            state_dir: var("MAKID_STATE_DIR").unwrap_or_else(|| "/var/lib/makios".into()).into(),
            allowed_hosts: list(var("MAKID_ALLOWED_HOSTS").unwrap_or_else(|| "localhost,127.0.0.1,[::1]".into())),
        })
    }
}
