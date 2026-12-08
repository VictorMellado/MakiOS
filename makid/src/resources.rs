//! Resource profiles and performance mode (Level 3).
//!
//! Each VM carries a [`ResourcePolicy`] in its libvirt metadata. The
//! [`plan`] function turns the running VMs, their policies and the host CPU
//! layout into a desired live state (vCPU/emulator pinning, CPU weight and
//! balloon size); the engine in `engine.rs` applies the difference through
//! libvirt every few seconds.
//!
//! * **Static** — the VM keeps exactly what the user configured: all its RAM
//!   (balloon never shrunk) and, optionally, vCPUs pinned to dedicated cores.
//! * **Dynamic** — the balloon follows the guest's real memory needs between a
//!   minimum and the configured maximum, and the VM in focus gets more CPU.
//! * **Performance mode** — overrides both: the VM gets exclusive cores (the
//!   host keeps a housekeeping core), top CPU priority and all its memory;
//!   other VMs are deprioritised, paused or saved to disk.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

/// XML namespace of the resource policy element in the domain metadata.
pub const RES_NS: &str = "https://makios.dev/xmlns/resources/1.0";
pub const RES_KEY: &str = "makires";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    #[default]
    Static,
    Dynamic,
}

/// What happens to the other VMs while one is in performance mode.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum OthersPolicy {
    /// Keep running with minimum priority, away from the dedicated cores.
    #[default]
    Lower,
    Pause,
    /// Save to disk (frees their RAM).
    Save,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ResourcePolicy {
    pub profile: Profile,
    /// Static: pin each vCPU to its own host core.
    #[serde(default)]
    pub dedicated_cpus: bool,
    /// Dynamic: lower bound of the balloon (default: half of the VM's RAM).
    #[serde(default)]
    pub min_memory_mib: Option<u64>,
    #[serde(default)]
    pub performance: bool,
    #[serde(default)]
    pub others: OthersPolicy,
}

impl ResourcePolicy {
    pub fn to_xml(&self) -> String {
        let profile = match self.profile {
            Profile::Static => "static",
            Profile::Dynamic => "dynamic",
        };
        let others = match self.others {
            OthersPolicy::Lower => "lower",
            OthersPolicy::Pause => "pause",
            OthersPolicy::Save => "save",
        };
        let min = self.min_memory_mib.map(|m| format!(" min-memory-mib='{m}'")).unwrap_or_default();
        format!(
            "<resources profile='{profile}' dedicated-cpus='{}' performance='{}' others='{others}'{min}/>",
            yes_no(self.dedicated_cpus),
            yes_no(self.performance)
        )
    }

    /// Parses the metadata element; unknown or missing values fall back to defaults.
    pub fn from_xml(xml: &str) -> Self {
        let Ok(doc) = roxmltree::Document::parse(xml) else { return Self::default() };
        let e = doc.root_element();
        let attr = |n: &str| e.attribute(n).unwrap_or_default();
        Self {
            profile: if attr("profile") == "dynamic" { Profile::Dynamic } else { Profile::Static },
            dedicated_cpus: attr("dedicated-cpus") == "yes",
            min_memory_mib: attr("min-memory-mib").parse().ok(),
            performance: attr("performance") == "yes",
            others: match attr("others") {
                "pause" => OthersPolicy::Pause,
                "save" => OthersPolicy::Save,
                _ => OthersPolicy::Lower,
            },
        }
    }
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

/// CPU weights (libvirt `cpu_shares`, mapped to cgroup v2 `cpu.weight`).
pub const SHARES_PERFORMANCE: u64 = 8192;
pub const SHARES_FOCUS: u64 = 2048;
pub const SHARES_NORMAL: u64 = 1024;
pub const SHARES_BACKGROUND: u64 = 128;

/// Memory figures of a running VM, in KiB.
#[derive(Debug, Clone, Copy, Default)]
pub struct MemInfo {
    pub max_kib: u64,
    pub current_kib: u64,
    /// Memory the guest actually uses (balloon size minus what it reports usable).
    pub used_kib: Option<u64>,
}

/// A running VM as seen by the planner.
#[derive(Debug, Clone)]
pub struct VmInput {
    pub uuid: String,
    pub vcpus: u32,
    pub paused: bool,
    pub policy: ResourcePolicy,
    pub mem: MemInfo,
}

/// Desired live state of one VM.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Desired {
    /// Host CPUs allowed for each vCPU.
    pub vcpu_pins: Vec<Vec<u32>>,
    pub emulator_pin: Vec<u32>,
    pub shares: u64,
    /// Balloon target (None = leave alone, e.g. paused VM).
    pub memory_kib: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct HostInput {
    pub cpus: Vec<u32>,
    pub mem_total_kib: u64,
    pub mem_available_kib: u64,
}

impl HostInput {
    /// Cores kept for the host (and the emulator threads): the first CPU when
    /// there are at least 4, none otherwise.
    pub fn housekeeping(&self) -> Vec<u32> {
        if self.cpus.len() >= 4 {
            self.cpus[..1].to_vec()
        } else {
            Vec::new()
        }
    }

    pub fn dedicable(&self) -> Vec<u32> {
        let hk = self.housekeeping();
        self.cpus.iter().copied().filter(|c| !hk.contains(c)).collect()
    }
}

const MIB: u64 = 1024;
/// Never shrink a dynamic VM below this, whatever its policy says.
const FLOOR_KIB: u64 = 256 * MIB;
/// Free memory a dynamic VM keeps on top of what it uses.
const HEADROOM_KIB: u64 = 384 * MIB;

/// Lower balloon bound of a dynamic VM.
pub fn min_memory_kib(p: &ResourcePolicy, max_kib: u64) -> u64 {
    let wanted = p.min_memory_mib.map(|m| m * MIB).unwrap_or(max_kib / 2);
    wanted.clamp(FLOOR_KIB.min(max_kib), max_kib)
}

/// Picks the VM that runs in performance mode: the focused one if it asked
/// for it, otherwise the one already in performance mode, otherwise the first.
pub fn pick_performance(vms: &[VmInput], focused: Option<&str>, current: Option<&str>) -> Option<String> {
    let candidates: Vec<&VmInput> = vms.iter().filter(|v| v.policy.performance && !v.paused).collect();
    let by = |id: Option<&str>| id.and_then(|id| candidates.iter().find(|v| v.uuid == id));
    by(focused).or_else(|| by(current)).or_else(|| candidates.first()).map(|v| v.uuid.clone())
}

/// Computes the desired live state for every running VM.
pub fn plan(host: &HostInput, vms: &[VmInput], focused: Option<&str>, perf: Option<&str>) -> BTreeMap<String, Desired> {
    let all = host.cpus.clone();
    let hk = host.housekeeping();
    let dedicable = host.dedicable();
    let mut out = BTreeMap::new();

    // ---- CPU placement --------------------------------------------------
    let mut pins: HashMap<&str, Vec<Vec<u32>>> = HashMap::new();
    let mut emulator: HashMap<&str, Vec<u32>> = HashMap::new();
    let perf_vm = perf.and_then(|p| vms.iter().find(|v| v.uuid == p));

    if let (Some(p), false) = (perf_vm, dedicable.is_empty()) {
        // One dedicated core per vCPU (wrapping if it has more vCPUs than cores).
        let taken: Vec<u32> = dedicable.iter().copied().take(p.vcpus as usize).collect();
        pins.insert(&p.uuid, (0..p.vcpus as usize).map(|i| vec![dedicable[i % dedicable.len()]]).collect());
        emulator.insert(&p.uuid, if hk.is_empty() { all.clone() } else { hk.clone() });
        // Everyone else lives on what is left (at least the housekeeping core).
        let mut rest: Vec<u32> = all.iter().copied().filter(|c| !taken.contains(c)).collect();
        if rest.is_empty() {
            rest = all.clone();
        }
        for v in vms.iter().filter(|v| v.uuid != p.uuid) {
            pins.insert(&v.uuid, vec![rest.clone(); v.vcpus as usize]);
            emulator.insert(&v.uuid, rest.clone());
        }
    } else {
        // Static VMs with dedicated cores get them in a stable order.
        let mut statics: Vec<&VmInput> =
            vms.iter().filter(|v| v.policy.profile == Profile::Static && v.policy.dedicated_cpus).collect();
        statics.sort_by(|a, b| a.uuid.cmp(&b.uuid));
        let mut next = 0usize;
        let mut reserved: Vec<u32> = Vec::new();
        for v in statics {
            if dedicable.is_empty() {
                break;
            }
            let cores: Vec<Vec<u32>> = (0..v.vcpus as usize)
                .map(|_| {
                    let c = dedicable[next % dedicable.len()];
                    next += 1;
                    vec![c]
                })
                .collect();
            reserved.extend(cores.iter().flatten());
            pins.insert(&v.uuid, cores);
            emulator.insert(&v.uuid, if hk.is_empty() { all.clone() } else { hk.clone() });
        }
        let mut shared: Vec<u32> = all.iter().copied().filter(|c| !reserved.contains(c)).collect();
        if shared.is_empty() {
            shared = all.clone();
        }
        for v in vms {
            pins.entry(&v.uuid).or_insert_with(|| vec![shared.clone(); v.vcpus as usize]);
            emulator.entry(&v.uuid).or_insert_with(|| shared.clone());
        }
    }

    // ---- memory pressure on the host ------------------------------------
    let host_tight = host.mem_total_kib > 0 && host.mem_available_kib * 100 / host.mem_total_kib < 15;

    for v in vms {
        let is_perf = perf_vm.is_some_and(|p| p.uuid == v.uuid);
        let shares = if is_perf {
            SHARES_PERFORMANCE
        } else if perf_vm.is_some() {
            SHARES_BACKGROUND
        } else if v.policy.profile == Profile::Dynamic && focused == Some(v.uuid.as_str()) {
            SHARES_FOCUS
        } else {
            SHARES_NORMAL
        };

        let memory_kib = if v.paused {
            None
        } else if is_perf || v.policy.profile == Profile::Static {
            Some(v.mem.max_kib)
        } else {
            let min = min_memory_kib(&v.policy, v.mem.max_kib);
            Some(match (perf_vm.is_some(), v.mem.used_kib) {
                // Someone needs the RAM: shrink to the minimum.
                (true, _) => min,
                (false, Some(used)) => {
                    let headroom = if host_tight { HEADROOM_KIB / 3 } else { HEADROOM_KIB };
                    let target = (used + used / 4 + headroom).clamp(min, v.mem.max_kib);
                    // Avoid fiddling with the balloon for small changes.
                    if target.abs_diff(v.mem.current_kib) < 64 * MIB {
                        v.mem.current_kib
                    } else {
                        target
                    }
                }
                // No stats from the guest (no balloon driver yet): keep everything.
                (false, None) => v.mem.max_kib,
            })
        };

        out.insert(
            v.uuid.clone(),
            Desired {
                vcpu_pins: pins.remove(v.uuid.as_str()).unwrap_or_default(),
                emulator_pin: emulator.remove(v.uuid.as_str()).unwrap_or_default(),
                shares,
                memory_kib,
            },
        );
    }
    out
}

/// libvirt cpumap: one bit per host CPU.
pub fn cpumap(cpus: &[u32], host_cpus: u32) -> Vec<u8> {
    let mut map = vec![0u8; (host_cpus as usize).div_ceil(8).max(1)];
    for &c in cpus {
        if let Some(b) = map.get_mut(c as usize / 8) {
            *b |= 1 << (c % 8);
        }
    }
    map
}

/// Parses a sysfs CPU list such as `0-3,6,8-9`.
pub fn parse_cpu_list(s: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for part in s.trim().split(',').filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                if let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) {
                    out.extend(a..=b);
                }
            }
            None => {
                if let Ok(c) = part.parse() {
                    out.push(c);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(n: u32) -> HostInput {
        HostInput { cpus: (0..n).collect(), mem_total_kib: 16 << 20, mem_available_kib: 8 << 20 }
    }

    fn vm(id: &str, vcpus: u32, policy: ResourcePolicy) -> VmInput {
        VmInput {
            uuid: id.into(),
            vcpus,
            paused: false,
            policy,
            mem: MemInfo { max_kib: 4 << 20, current_kib: 4 << 20, used_kib: Some(1 << 20) },
        }
    }

    #[test]
    fn policy_xml_round_trip() {
        let p = ResourcePolicy {
            profile: Profile::Dynamic,
            dedicated_cpus: true,
            min_memory_mib: Some(1024),
            performance: true,
            others: OthersPolicy::Save,
        };
        assert_eq!(ResourcePolicy::from_xml(&p.to_xml()), p);
        assert_eq!(ResourcePolicy::from_xml("<garbage"), ResourcePolicy::default());
    }

    #[test]
    fn cpu_lists_and_maps() {
        assert_eq!(parse_cpu_list("0-3,6,8-9\n"), vec![0, 1, 2, 3, 6, 8, 9]);
        assert_eq!(cpumap(&[0, 3, 9], 12), vec![0b0000_1001, 0b0000_0010]);
    }

    #[test]
    fn performance_mode_gets_exclusive_cores() {
        let h = host(6);
        let perf = ResourcePolicy { performance: true, ..Default::default() };
        let vms = vec![vm("a", 4, perf), vm("b", 4, ResourcePolicy::default())];
        let p = pick_performance(&vms, None, None);
        assert_eq!(p.as_deref(), Some("a"));
        let d = plan(&h, &vms, None, p.as_deref());
        // "a": cores 1-4, one each; emulator on the housekeeping core 0.
        assert_eq!(d["a"].vcpu_pins, vec![vec![1], vec![2], vec![3], vec![4]]);
        assert_eq!(d["a"].emulator_pin, vec![0]);
        assert_eq!(d["a"].shares, SHARES_PERFORMANCE);
        assert_eq!(d["a"].memory_kib, Some(4 << 20));
        // "b": confined to the cores "a" does not use, lowest priority.
        assert_eq!(d["b"].vcpu_pins, vec![vec![0, 5]; 4]);
        assert_eq!(d["b"].shares, SHARES_BACKGROUND);
    }

    #[test]
    fn focused_performance_vm_wins() {
        let perf = ResourcePolicy { performance: true, ..Default::default() };
        let vms = vec![vm("a", 2, perf), vm("b", 2, perf)];
        assert_eq!(pick_performance(&vms, Some("b"), Some("a")).as_deref(), Some("b"));
        assert_eq!(pick_performance(&vms, None, Some("b")).as_deref(), Some("b"));
        let mut paused = vms.clone();
        paused[0].paused = true;
        assert_eq!(pick_performance(&paused, Some("a"), None).as_deref(), Some("b"));
    }

    #[test]
    fn static_dedicated_and_shared_vms() {
        let h = host(6);
        let ded = ResourcePolicy { dedicated_cpus: true, ..Default::default() };
        let dynp = ResourcePolicy { profile: Profile::Dynamic, ..Default::default() };
        let vms = vec![vm("s", 2, ded), vm("d", 2, dynp)];
        let d = plan(&h, &vms, Some("d"), None);
        assert_eq!(d["s"].vcpu_pins, vec![vec![1], vec![2]]);
        assert_eq!(d["d"].vcpu_pins, vec![vec![0, 3, 4, 5]; 2]);
        assert_eq!(d["s"].memory_kib, Some(4 << 20), "static keeps all its RAM");
        assert_eq!(d["d"].shares, SHARES_FOCUS, "focused dynamic VM gets more CPU");
        assert_eq!(d["s"].shares, SHARES_NORMAL);
    }

    #[test]
    fn dynamic_balloon_follows_usage_within_limits() {
        let h = host(4);
        let dynp = ResourcePolicy { profile: Profile::Dynamic, min_memory_mib: Some(1024), ..Default::default() };
        let mut v = vm("d", 2, dynp);
        // Uses 1 GiB → 1.25 GiB + 384 MiB headroom = 1664 MiB.
        assert_eq!(plan(&h, &[v.clone()], None, None)["d"].memory_kib, Some(1664 * MIB));
        // Heavy use is capped at the maximum.
        v.mem.used_kib = Some(4 << 20);
        assert_eq!(plan(&h, &[v.clone()], None, None)["d"].memory_kib, Some(4 << 20));
        // No guest stats: leave it all.
        v.mem.used_kib = None;
        assert_eq!(plan(&h, &[v.clone()], None, None)["d"].memory_kib, Some(4 << 20));
        // Another VM in performance mode: shrink to the minimum.
        let perf = vm("p", 2, ResourcePolicy { performance: true, ..Default::default() });
        let both = [v, perf];
        assert_eq!(plan(&h, &both, None, Some("p"))["d"].memory_kib, Some(1024 * MIB));
    }

    #[test]
    fn small_hosts_have_no_housekeeping_core() {
        let h = host(2);
        let perf = ResourcePolicy { performance: true, ..Default::default() };
        let d = plan(&h, &[vm("a", 2, perf)], None, Some("a"));
        // No housekeeping core on 2 CPUs: vCPUs still map 1:1, emulator anywhere.
        assert_eq!(d["a"].vcpu_pins, vec![vec![0], vec![1]]);
        assert_eq!(d["a"].emulator_pin, vec![0, 1]);
        assert_eq!(d["a"].shares, SHARES_PERFORMANCE);
    }
}
