//! Saved server machines ("places"): ~/.config/winebox/config.json (Windows: %APPDATA%\winebox\config.json)

use crate::target::Target;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Place {
    pub name: String,
    pub target: Target,
    #[serde(default = "default_base")]
    pub base: String,
}

pub fn default_base() -> String {
    "~/winebox".into()
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub places: Vec<Place>,
    #[serde(default)]
    pub current: usize,
    /// GUI: show every setting and tool
    #[serde(default)]
    pub advanced: bool,
}

pub fn path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("winebox").join("config.json")
}

impl Config {
    pub fn load() -> Config {
        let mut c: Config = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if c.places.is_empty() && cfg!(target_os = "linux") {
            c.places.push(Place { name: "this PC".into(), target: Target::Local, base: default_base() });
        }
        if c.current >= c.places.len() {
            c.current = 0;
        }
        c
    }

    pub fn save(&self) {
        let p = path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::to_vec_pretty(self).unwrap());
    }

    pub fn current(&self) -> Option<&Place> {
        self.places.get(self.current)
    }

    pub fn find(&self, name: &str) -> Option<&Place> {
        self.places.iter().find(|p| p.name == name)
    }

    pub fn add(&mut self, p: Place) -> usize {
        if let Some(i) = self.places.iter().position(|x| x.name == p.name) {
            self.places[i] = p;
            i
        } else {
            self.places.push(p);
            self.places.len() - 1
        }
    }
}

/// "user@host", "user@host:2222", "local", "wsl", "wsl:Ubuntu" -> Target
pub fn parse_target(s: &str) -> Target {
    let s = s.trim();
    if s == "local" || s == "this PC" {
        return Target::Local;
    }
    if s == "wsl" {
        return Target::Wsl { distro: None };
    }
    if let Some(d) = s.strip_prefix("wsl:") {
        return Target::Wsl { distro: Some(d.to_string()) };
    }
    if let Some((h, p)) = s.rsplit_once(':') {
        if let Ok(port) = p.parse() {
            return Target::Ssh { host: h.to_string(), port: Some(port) };
        }
    }
    Target::Ssh { host: s.to_string(), port: None }
}
