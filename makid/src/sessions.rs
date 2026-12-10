// SPDX-License-Identifier: GPL-3.0-or-later
//! Session Manager.
//!
//! A *session* is a VM as seen from the desktop: whether its screen is open,
//! how it is displayed (window / fullscreen) and what happens to it when the
//! user switches to another system (keep running, pause, or save to disk).
//! Exactly one session (or none: the MakiOS desktop) is *active* at a time.
//!
//! Preferences are persisted as JSON in the state directory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{ApiError, ApiResult};
use crate::libvirt::{Action, Libvirt, VmState, VmSummary};

/// How a session's screen is presented.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum DisplayMode {
    /// Inside a window on the MakiOS desktop.
    #[default]
    Window,
    /// Takes the whole screen, like a separate computer.
    Fullscreen,
}

/// What to do with a VM when the user switches away from it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum LeavePolicy {
    /// Keep running in the background.
    #[default]
    Keep,
    /// Pause vCPUs (memory stays allocated; instant resume).
    Pause,
    /// Save memory to disk and free host resources (slower resume).
    Save,
}

/// Persisted per-VM session preferences.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct SessionPrefs {
    #[serde(default)]
    pub display_mode: DisplayMode,
    #[serde(default)]
    pub on_leave: LeavePolicy,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    prefs: HashMap<String, SessionPrefs>,
    /// Sessions whose screen is open, in opening order.
    #[serde(default)]
    open: Vec<String>,
    #[serde(default)]
    active: Option<String>,
}

/// A session as returned by the API.
#[derive(Debug, Serialize)]
pub struct Session {
    #[serde(flatten)]
    pub vm: VmSummary,
    #[serde(flatten)]
    pub prefs: SessionPrefs,
    pub open: bool,
}

#[derive(Debug, Serialize)]
pub struct SessionsView {
    /// Active session UUID; `None` means the MakiOS desktop has focus.
    pub active: Option<String>,
    pub sessions: Vec<Session>,
}

/// Partial update of session preferences.
#[derive(Debug, Deserialize)]
pub struct UpdatePrefs {
    pub display_mode: Option<DisplayMode>,
    pub on_leave: Option<LeavePolicy>,
}

pub struct SessionManager {
    path: PathBuf,
    store: Mutex<Store>,
}

impl SessionManager {
    /// Loads persisted state from `<state_dir>/sessions.json` (missing file = empty).
    pub fn load(state_dir: &Path) -> Self {
        let path = state_dir.join("sessions.json");
        let store = std::fs::read(&path)
            .ok()
            .and_then(|b| match serde_json::from_slice(&b) {
                Ok(s) => Some(s),
                Err(e) => {
                    tracing::warn!("{} no válido, se ignora: {e}", path.display());
                    None
                }
            })
            .unwrap_or_default();
        Self { path, store: Mutex::new(store) }
    }

    fn persist(&self, store: &Store) {
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = self.path.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(store)?)?;
            std::fs::rename(tmp, &self.path)
        };
        if let Err(e) = write() {
            tracing::warn!("no se pudo guardar {}: {e}", self.path.display());
        }
    }

    /// UUID of the focused session, if any.
    pub fn active(&self) -> Option<String> {
        self.store.lock().unwrap().active.clone()
    }

    /// Current view. Forgets sessions of VMs that no longer exist.
    pub fn view(&self, lv: &Libvirt) -> ApiResult<SessionsView> {
        let vms = lv.list_vms()?;
        let mut store = self.store.lock().unwrap();
        let before = (store.open.len(), store.active.clone(), store.prefs.len());
        store.open.retain(|u| vms.iter().any(|v| &v.uuid == u));
        store.prefs.retain(|u, _| vms.iter().any(|v| &v.uuid == u));
        if store.active.as_ref().is_some_and(|a| !vms.iter().any(|v| &v.uuid == a)) {
            store.active = None;
        }
        if before != (store.open.len(), store.active.clone(), store.prefs.len()) {
            self.persist(&store);
        }

        let sessions = vms
            .into_iter()
            .map(|vm| Session {
                prefs: store.prefs.get(&vm.uuid).copied().unwrap_or_default(),
                open: store.open.contains(&vm.uuid),
                vm,
            })
            .collect();
        Ok(SessionsView { active: store.active.clone(), sessions })
    }

    /// Applies the leave policy of `uuid` (the session losing focus).
    fn leave(&self, lv: &Libvirt, uuid: &str, policy: LeavePolicy) {
        let action = match policy {
            LeavePolicy::Keep => return,
            LeavePolicy::Pause => Action::Pause,
            LeavePolicy::Save => Action::Save,
        };
        match lv.vm(uuid) {
            Ok(vm) if vm.summary.state == VmState::Running => {
                if let Err(e) = lv.action(uuid, action) {
                    tracing::warn!("política de salida {policy:?} sobre {uuid} falló: {e}");
                }
            }
            _ => {}
        }
    }

    /// Makes `uuid` the active session: powers it on/resumes it as needed and
    /// applies the leave policy of the previously active session.
    pub fn activate(&self, lv: &Libvirt, uuid: &str) -> ApiResult<SessionsView> {
        let vm = lv.vm(uuid)?.summary;
        let previous = {
            let store = self.store.lock().unwrap();
            store
                .active
                .clone()
                .filter(|p| p != uuid)
                .map(|p| (store.prefs.get(&p).copied().unwrap_or_default().on_leave, p))
        };

        // Bring the target up first so a failure leaves the previous session untouched.
        match vm.state {
            VmState::Shutoff | VmState::Crashed => lv.action(uuid, Action::Start)?,
            VmState::Paused => lv.action(uuid, Action::Resume)?,
            VmState::Suspended => {
                return Err(ApiError::Conflict(
                    "la VM está suspendida por el invitado; despiértala desde dentro".into(),
                ))
            }
            _ => {}
        }
        if let Some((policy, prev)) = previous {
            self.leave(lv, &prev, policy);
        }

        {
            let mut store = self.store.lock().unwrap();
            if !store.open.iter().any(|u| u == uuid) {
                store.open.push(uuid.to_string());
            }
            store.active = Some(uuid.to_string());
            self.persist(&store);
        }
        tracing::info!("sesión activa: {}", vm.name);
        self.view(lv)
    }

    /// Returns focus to the MakiOS desktop.
    pub fn home(&self, lv: &Libvirt) -> ApiResult<SessionsView> {
        let previous = {
            let mut store = self.store.lock().unwrap();
            let prev = store.active.take().map(|p| (store.prefs.get(&p).copied().unwrap_or_default().on_leave, p));
            self.persist(&store);
            prev
        };
        if let Some((policy, prev)) = previous {
            self.leave(lv, &prev, policy);
        }
        self.view(lv)
    }

    /// Closes a session's screen (the VM keeps its current power state).
    pub fn close(&self, lv: &Libvirt, uuid: &str) -> ApiResult<SessionsView> {
        {
            let mut store = self.store.lock().unwrap();
            store.open.retain(|u| u != uuid);
            if store.active.as_deref() == Some(uuid) {
                store.active = None;
            }
            self.persist(&store);
        }
        self.view(lv)
    }

    pub fn update(&self, lv: &Libvirt, uuid: &str, req: UpdatePrefs) -> ApiResult<SessionsView> {
        lv.vm(uuid)?; // validates the UUID and that the VM exists
        {
            let mut store = self.store.lock().unwrap();
            let prefs = store.prefs.entry(uuid.to_string()).or_default();
            if let Some(m) = req.display_mode {
                prefs.display_mode = m;
            }
            if let Some(p) = req.on_leave {
                prefs.on_leave = p;
            }
            self.persist(&store);
        }
        self.view(lv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::libvirt::CreateVm;
    use crate::xml::OsFamily;

    fn lv() -> Libvirt {
        Libvirt::new(Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            libvirt_uri: "test:///default".into(),
            ui_dir: None,
            iso_dirs: vec![],
            storage_pool: "default-pool".into(),
            storage_path: "/default-pool".into(),
            allowed_hosts: vec![],
            state_dir: std::env::temp_dir(),
            power: false,
        })
    }

    fn create(lv: &Libvirt, name: &str) -> String {
        lv.create_vm(CreateVm {
            name: name.into(),
            os: OsFamily::Linux,
            vcpus: 1,
            memory_mib: 256,
            disk_gib: 1,
            iso_path: None,
            start: false,
            uefi: None,
            tpm: None,
        })
        .unwrap()
        .summary
        .uuid
    }

    #[test]
    fn switching_applies_policies_and_persists() {
        let dir = std::env::temp_dir().join(format!("makid-sessions-{}", uuid::Uuid::new_v4()));
        let lv = lv();
        let a = create(&lv, "sess-a");
        let b = create(&lv, "sess-b");
        let sm = SessionManager::load(&dir);

        // Activating a stopped VM starts it.
        let v = sm.activate(&lv, &a).unwrap();
        assert_eq!(v.active.as_deref(), Some(a.as_str()));
        assert_eq!(lv.vm(&a).unwrap().summary.state, VmState::Running);

        // With "pause" policy, switching away pauses A; coming back resumes it.
        sm.update(
            &lv,
            &a,
            UpdatePrefs { display_mode: Some(DisplayMode::Fullscreen), on_leave: Some(LeavePolicy::Pause) },
        )
        .unwrap();
        sm.activate(&lv, &b).unwrap();
        assert_eq!(lv.vm(&a).unwrap().summary.state, VmState::Paused);
        assert_eq!(lv.vm(&b).unwrap().summary.state, VmState::Running);
        sm.activate(&lv, &a).unwrap();
        assert_eq!(lv.vm(&a).unwrap().summary.state, VmState::Running);

        // Home applies the leave policy too; state survives a reload.
        sm.home(&lv).unwrap();
        assert_eq!(lv.vm(&a).unwrap().summary.state, VmState::Paused);
        let reloaded = SessionManager::load(&dir).view(&lv).unwrap();
        assert_eq!(reloaded.active, None);
        let sa = reloaded.sessions.iter().find(|s| s.vm.uuid == a).unwrap();
        assert!(sa.open);
        assert_eq!(sa.prefs.display_mode, DisplayMode::Fullscreen);
        assert_eq!(sa.prefs.on_leave, LeavePolicy::Pause);

        // Closing a session keeps the VM as is; deleting the VM forgets it.
        sm.close(&lv, &b).unwrap();
        assert!(!sm.view(&lv).unwrap().sessions.iter().find(|s| s.vm.uuid == b).unwrap().open);
        lv.delete_vm(&a, true).unwrap();
        lv.delete_vm(&b, true).unwrap();
        assert!(sm.view(&lv).unwrap().sessions.iter().all(|s| s.vm.uuid != a));
        let _ = std::fs::remove_dir_all(dir);
    }
}
