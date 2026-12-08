//! Resource engine: periodically reconciles the live state of running VMs
//! with what their resource policies ask for (see `resources.rs`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::Notify;

use crate::api::Shared;
use crate::libvirt::{Action, VmState};
use crate::resources::{self, Desired, HostInput, OthersPolicy};

const TICK: Duration = Duration::from_secs(3);

/// What performance mode did to another VM, to undo it later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Displaced {
    Paused,
    Saved,
}

#[derive(Debug, Default)]
struct State {
    applied: HashMap<String, Desired>,
    performance: Option<String>,
    displaced: Vec<(String, Displaced)>,
    /// None until tried; false when the host has no cgroup CPU controller.
    cgroups: Option<bool>,
    host_cpus: Vec<u32>,
    last_error: Option<String>,
}

/// Public view for the API / UI.
#[derive(Debug, Serialize)]
pub struct EngineStatus {
    pub host_cpus: Vec<u32>,
    pub housekeeping: Vec<u32>,
    /// CPU priorities available (cgroups).
    pub cpu_weights: Option<bool>,
    pub performance_vm: Option<String>,
    pub displaced: Vec<(String, Displaced)>,
    pub vms: BTreeMap<String, Desired>,
    pub last_error: Option<String>,
}

#[derive(Default)]
pub struct Engine {
    state: Mutex<State>,
    wake: Notify,
}

fn host_input() -> HostInput {
    let cpus = std::fs::read_to_string("/sys/devices/system/cpu/online")
        .map(|s| resources::parse_cpu_list(&s))
        .ok()
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| (0..std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1)).collect());
    let (total, avail) = crate::host::read_memory().unwrap_or((0, 0));
    HostInput { cpus, mem_total_kib: total, mem_available_kib: avail }
}

impl Engine {
    /// Requests an immediate reconciliation (after a policy or session change).
    pub fn kick(&self) {
        self.wake.notify_one();
    }

    pub fn status(&self) -> EngineStatus {
        let st = self.state.lock().unwrap();
        let host = HostInput { cpus: st.host_cpus.clone(), ..Default::default() };
        EngineStatus {
            housekeeping: host.housekeeping(),
            host_cpus: st.host_cpus.clone(),
            cpu_weights: st.cgroups,
            performance_vm: st.performance.clone(),
            displaced: st.displaced.clone(),
            vms: st.applied.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            last_error: st.last_error.clone(),
        }
    }

    /// Runs forever: one reconciliation per tick or kick.
    pub async fn run(app: Shared) {
        loop {
            let a = app.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || a.engine.reconcile(&a)).await {
                tracing::warn!("motor de recursos: {e}");
            }
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = app.engine.wake.notified() => {}
            }
        }
    }

    fn reconcile(&self, app: &Shared) {
        let lv = &app.libvirt;
        let mut vms = match lv.resource_inputs() {
            Ok(v) => v,
            Err(e) => {
                self.state.lock().unwrap().last_error = Some(e.to_string());
                return;
            }
        };
        let focused = app.sessions.active();
        let host = host_input();
        let mut st = self.state.lock().unwrap();
        st.host_cpus = host.cpus.clone();
        st.last_error = None;

        // ---- performance mode transitions -------------------------------
        let perf = resources::pick_performance(&vms, focused.as_deref(), st.performance.as_deref());
        if perf != st.performance {
            for (uuid, how) in std::mem::take(&mut st.displaced) {
                let restore = match (how, lv.vm(&uuid).map(|v| v.summary)) {
                    (Displaced::Paused, Ok(v)) if v.state == VmState::Paused => Some(Action::Resume),
                    (Displaced::Saved, Ok(v)) if v.state == VmState::Shutoff && v.saved => Some(Action::Start),
                    _ => None,
                };
                if let Some(a) = restore {
                    match lv.action(&uuid, a) {
                        Ok(()) => tracing::info!("modo rendimiento terminado: {uuid} restaurada ({a:?})"),
                        Err(e) => tracing::warn!("no se pudo restaurar {uuid}: {e}"),
                    }
                }
            }
            if let Some(p) = &perf {
                let others = vms.iter().find(|v| &v.uuid == p).map(|v| v.policy.others).unwrap_or_default();
                let (action, mark) = match others {
                    OthersPolicy::Lower => (None, Displaced::Paused),
                    OthersPolicy::Pause => (Some(Action::Pause), Displaced::Paused),
                    OthersPolicy::Save => (Some(Action::Save), Displaced::Saved),
                };
                if let Some(action) = action {
                    for v in vms.iter().filter(|v| &v.uuid != p && !v.paused) {
                        match lv.action(&v.uuid, action) {
                            Ok(()) => st.displaced.push((v.uuid.clone(), mark)),
                            Err(e) => tracing::warn!("modo rendimiento: no se pudo apartar {}: {e}", v.uuid),
                        }
                    }
                    // Saved VMs are gone, paused ones changed state.
                    vms = lv.resource_inputs().unwrap_or_default();
                }
                tracing::info!("modo rendimiento activo: {p} (otras VMs: {others:?})");
            } else {
                tracing::info!("modo rendimiento desactivado");
            }
            st.performance = perf.clone();
        }

        // ---- apply the plan -----------------------------------------------
        let desired = resources::plan(&host, &vms, focused.as_deref(), perf.as_deref());
        let ncpus = host.cpus.iter().max().map(|m| m + 1).unwrap_or(1);
        let try_shares = st.cgroups != Some(false);
        for (uuid, want) in &desired {
            let have = st.applied.get(uuid);
            if have == Some(want) {
                continue;
            }
            match lv.apply_desired(uuid, want, have, ncpus, try_shares) {
                Ok(shares_ok) => {
                    if try_shares && st.cgroups.is_none() {
                        st.cgroups = Some(shares_ok);
                        if !shares_ok {
                            tracing::warn!("sin controlador de CPU de cgroups: no se aplicarán prioridades de CPU");
                        }
                    }
                    st.applied.insert(uuid.clone(), want.clone());
                }
                Err(e) => {
                    tracing::warn!("no se pudo aplicar la política de {uuid}: {e}");
                    st.last_error = Some(e.to_string());
                }
            }
        }
        st.applied.retain(|k, _| desired.contains_key(k));
    }
}
