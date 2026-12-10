// SPDX-License-Identifier: GPL-3.0-or-later
//! Host screens, as published by the desktop session (`wlr-randr --json`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Display {
    /// Output name, e.g. `HDMI-A-1`.
    pub name: String,
    pub description: String,
    /// Position and size in the desktop layout (logical pixels).
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Deserialize)]
struct WlrOutput {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    modes: Vec<WlrMode>,
    position: Option<WlrPos>,
    #[serde(default)]
    scale: Option<f64>,
}

#[derive(Deserialize)]
struct WlrMode {
    width: u32,
    height: u32,
    #[serde(default)]
    current: bool,
}

#[derive(Deserialize)]
struct WlrPos {
    x: i32,
    y: i32,
}

/// Parses `wlr-randr --json`: enabled outputs with their current mode.
pub fn parse_wlr_randr(json: &str) -> Vec<Display> {
    let outputs: Vec<WlrOutput> = serde_json::from_str(json).unwrap_or_default();
    let mut out: Vec<Display> = outputs
        .into_iter()
        .filter(|o| o.enabled)
        .filter_map(|o| {
            let mode = o.modes.iter().find(|m| m.current)?;
            let scale = o.scale.filter(|s| *s > 0.0).unwrap_or(1.0);
            let pos = o.position.unwrap_or(WlrPos { x: 0, y: 0 });
            Some(Display {
                width: (mode.width as f64 / scale).round() as u32,
                height: (mode.height as f64 / scale).round() as u32,
                x: pos.x,
                y: pos.y,
                description: o.description,
                name: o.name,
            })
        })
        .collect();
    out.sort_by_key(|d| (d.x, d.y));
    out
}

/// Screens of the MakiOS desktop (empty when not running under maki-shell).
pub fn list() -> Vec<Display> {
    let path = std::env::var("MAKID_OUTPUTS_FILE").unwrap_or_else(|_| "/run/makios-desktop/outputs.json".into());
    std::fs::read_to_string(path).map(|j| parse_wlr_randr(&j)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_screens() {
        let json = r#"[
          {"name":"HDMI-A-1","description":"Dell U2720Q","enabled":true,
           "modes":[{"width":3840,"height":2160,"refresh":60.0,"preferred":true,"current":true}],
           "position":{"x":1920,"y":0},"transform":"normal","scale":2.0},
          {"name":"eDP-1","description":"Panel","enabled":true,
           "modes":[{"width":1920,"height":1080,"refresh":60.0,"preferred":true,"current":true},
                    {"width":1280,"height":720,"refresh":60.0,"preferred":false,"current":false}],
           "position":{"x":0,"y":0},"scale":1.0},
          {"name":"DP-2","description":"Off","enabled":false,"modes":[],"position":{"x":0,"y":0}}
        ]"#;
        let d = parse_wlr_randr(json);
        assert_eq!(d.len(), 2, "disabled outputs are ignored");
        assert_eq!((d[0].name.as_str(), d[0].x, d[0].width, d[0].height), ("eDP-1", 0, 1920, 1080));
        assert_eq!((d[1].name.as_str(), d[1].x, d[1].width, d[1].height), ("HDMI-A-1", 1920, 1920, 1080));
        assert!(parse_wlr_randr("not json").is_empty());
    }
}
