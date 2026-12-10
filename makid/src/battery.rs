// SPDX-License-Identifier: GPL-3.0-or-later
//! Battery and AC adapter status from `/sys/class/power_supply`.

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Serialize, PartialEq, Eq, Default)]
pub struct BatteryStatus {
    /// The machine has a system battery (i.e. it is a laptop/tablet).
    pub present: bool,
    pub percent: Option<u8>,
    /// `charging`, `discharging`, `full`, `not-charging` or `unknown`.
    pub status: String,
    pub charging: bool,
    /// Mains adapter plugged in, when known.
    pub ac_online: Option<bool>,
    /// Estimated minutes until empty (discharging) or full (charging).
    pub minutes_left: Option<u32>,
}

fn read(dir: &Path, file: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(file)).ok().map(|s| s.trim().to_string())
}

fn read_u64(dir: &Path, file: &str) -> Option<u64> {
    read(dir, file).and_then(|s| s.parse().ok())
}

pub struct Battery {
    root: PathBuf,
}

impl Battery {
    pub fn new() -> Self {
        let root = std::env::var("MAKID_POWER_SUPPLY_DIR")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/sys/class/power_supply".into());
        Self { root: root.into() }
    }

    #[cfg(test)]
    fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn status(&self) -> BatteryStatus {
        let mut out = BatteryStatus { status: "unknown".into(), ..Default::default() };
        let Ok(entries) = std::fs::read_dir(&self.root) else { return out };

        // Totals over all system batteries: (now, full, rate) in µWh/µW or µAh/µA.
        let (mut now, mut full, mut rate) = (0u64, 0u64, 0u64);
        let mut capacities = Vec::new();
        let mut statuses = Vec::new();
        for e in entries.flatten() {
            let dir = e.path();
            match read(&dir, "type").as_deref() {
                Some("Mains") | Some("USB") => {
                    if let Some(online) = read(&dir, "online") {
                        let on = online == "1";
                        out.ac_online = Some(out.ac_online.unwrap_or(false) || on);
                    }
                }
                Some("Battery") => {
                    // Peripheral batteries (mouse, headset) report scope=Device.
                    if read(&dir, "scope").as_deref() == Some("Device") || read(&dir, "present").as_deref() == Some("0")
                    {
                        continue;
                    }
                    out.present = true;
                    if let Some(c) = read_u64(&dir, "capacity") {
                        capacities.push(c.min(100));
                    }
                    if let Some(s) = read(&dir, "status") {
                        statuses.push(s.to_lowercase().replace(' ', "-"));
                    }
                    let energy = read_u64(&dir, "energy_now").zip(read_u64(&dir, "energy_full"));
                    let charge = read_u64(&dir, "charge_now").zip(read_u64(&dir, "charge_full"));
                    if let Some((n, f)) = energy.or(charge) {
                        now += n;
                        full += f;
                        rate += read_u64(&dir, if energy.is_some() { "power_now" } else { "current_now" }).unwrap_or(0);
                    }
                }
                _ => {}
            }
        }
        if !out.present {
            return out;
        }

        out.percent = if full > 0 {
            Some(((now * 100 + full / 2) / full).min(100) as u8)
        } else if !capacities.is_empty() {
            Some((capacities.iter().sum::<u64>() / capacities.len() as u64) as u8)
        } else {
            None
        };
        out.status = if statuses.iter().any(|s| s == "charging") {
            "charging"
        } else if statuses.iter().any(|s| s == "discharging") {
            "discharging"
        } else if !statuses.is_empty() && statuses.iter().all(|s| s == "full") {
            "full"
        } else if statuses.iter().any(|s| s == "not-charging") {
            "not-charging"
        } else {
            "unknown"
        }
        .to_string();
        out.charging = out.status == "charging";
        if rate > 0 && full > 0 {
            let remaining = match out.status.as_str() {
                "discharging" => Some(now),
                "charging" => Some(full.saturating_sub(now)),
                _ => None,
            };
            out.minutes_left = remaining.map(|r| (r * 60 / rate) as u32);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply(root: &Path, name: &str, files: &[(&str, &str)]) {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        for (f, v) in files {
            std::fs::write(d.join(f), v).unwrap();
        }
    }

    fn tmp() -> PathBuf {
        std::env::temp_dir().join(format!("makid-bat-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn desktop_without_battery() {
        let root = tmp();
        supply(&root, "AC", &[("type", "Mains"), ("online", "1")]);
        let s = Battery::with_root(root.clone()).status();
        assert!(!s.present);
        assert_eq!(s.ac_online, Some(true));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn laptop_discharging_with_energy_counters() {
        let root = tmp();
        supply(&root, "AC", &[("type", "Mains"), ("online", "0")]);
        supply(
            &root,
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Discharging"),
                ("capacity", "62"),
                ("energy_now", "31000000"),
                ("energy_full", "50000000"),
                ("power_now", "10000000"),
            ],
        );
        // A wireless mouse must be ignored.
        supply(&root, "hidpp_battery_0", &[("type", "Battery"), ("scope", "Device"), ("capacity", "5")]);
        let s = Battery::with_root(root.clone()).status();
        assert!(s.present);
        assert_eq!(s.percent, Some(62));
        assert_eq!(s.status, "discharging");
        assert!(!s.charging);
        assert_eq!(s.ac_online, Some(false));
        assert_eq!(s.minutes_left, Some(186)); // 31 Wh / 10 W = 3.1 h
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn laptop_charging_with_capacity_only() {
        let root = tmp();
        supply(&root, "ADP1", &[("type", "Mains"), ("online", "1")]);
        supply(&root, "BAT1", &[("type", "Battery"), ("status", "Charging"), ("capacity", "40")]);
        let s = Battery::with_root(root.clone()).status();
        assert_eq!((s.percent, s.charging, s.minutes_left), (Some(40), true, None));
        let _ = std::fs::remove_dir_all(root);
    }
}
