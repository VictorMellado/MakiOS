// SPDX-License-Identifier: GPL-3.0-or-later
//! Host resource sampling from `/proc` (makid runs on the virtualization host).

use std::sync::Mutex;

/// Aggregate CPU counters from `/proc/stat`: (busy, total) jiffies.
fn read_cpu_counters() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    let v: Vec<u64> = line.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest time is already in user).
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    let total: u64 = v.iter().take(8).sum();
    Some((total - idle, total))
}

/// Memory figures from `/proc/meminfo`, in KiB: (total, available).
pub fn read_memory() -> Option<(u64, u64)> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| {
        info.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|n| n.parse::<u64>().ok())
    };
    Some((field("MemTotal:")?, field("MemAvailable:")?))
}

/// Computes host CPU usage between successive calls.
#[derive(Default)]
pub struct CpuSampler {
    last: Mutex<Option<(u64, u64)>>,
}

impl CpuSampler {
    /// Returns usage in percent since the previous call (0 on first call).
    pub fn sample(&self) -> f64 {
        let Some(now) = read_cpu_counters() else { return 0.0 };
        let mut last = self.last.lock().unwrap();
        let usage = match *last {
            Some((busy0, total0)) if now.1 > total0 => {
                (now.0.saturating_sub(busy0)) as f64 * 100.0 / (now.1 - total0) as f64
            }
            _ => 0.0,
        };
        *last = Some(now);
        usage.clamp(0.0, 100.0)
    }
}
