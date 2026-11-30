//! Persistent BuffCord configuration stored in `%LOCALAPPDATA%\BuffCord\config.json`.

use crate::plugins::{default_plugin_states, BUILTIN_PLUGINS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GameModeConfig {
    /// Automatically strip/suspend WebView2 when switching to a game or another window.
    pub auto_hibernate: bool,
    /// When true (default), uses WebView2 TrySuspend + SetIsVisible(false) + full process-tree
    /// RAM trimming so returning to BuffCord restores Discord instantaneously (~0.01s) with
    /// 0% CPU/GPU usage while tabbed out. When false, destroys WebView2 completely on tab-out.
    pub instant_resume: bool,
    /// Delay in milliseconds after losing focus before stripping (prevents flicker on quick clicks).
    pub hibernate_delay_ms: u64,
    /// Minimize to Windows System Tray and strip when clicking the Close (X) button.
    pub close_to_tray: bool,
    /// Play default Discord ping sound when pinged in Game Mode.
    pub play_ping_sound: bool,
    /// Show native Windows Toast notification when pinged in Game Mode.
    pub show_toast_notifications: bool,
    /// Also alert on `@everyone` / `@here` mentions while in Game Mode.
    pub alert_on_everyone: bool,
    /// Flash the Windows taskbar entry when pinged in Game Mode.
    pub flash_taskbar_on_ping: bool,
}

impl Default for GameModeConfig {
    fn default() -> Self {
        Self {
            auto_hibernate: true,
            instant_resume: true,
            hibernate_delay_ms: 1500,
            close_to_tray: true,
            play_ping_sound: true,
            show_toast_notifications: true,
            alert_on_everyone: true,
            flash_taskbar_on_ping: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BuffCordConfig {
    pub game_mode: GameModeConfig,
    /// Map of plugin id -> enabled state.
    pub plugins: BTreeMap<String, bool>,
    /// Vencord-style QuickCSS snippet injected when the `quick_css` plugin is enabled.
    pub quick_css: String,
    /// Last saved window dimensions.
    pub window_width: u32,
    pub window_height: u32,
}

impl Default for BuffCordConfig {
    fn default() -> Self {
        Self {
            game_mode: GameModeConfig::default(),
            plugins: default_plugin_states(),
            quick_css: String::new(),
            window_width: 1200,
            window_height: 780,
        }
    }
}

impl BuffCordConfig {
    pub fn load_from(dir: &Path) -> Self {
        let path = dir.join("config.json");
        let mut cfg = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<BuffCordConfig>(&s).ok())
            .unwrap_or_default();

        // Backfill any newly added built-in plugins on upgrades
        for p in BUILTIN_PLUGINS {
            cfg.plugins
                .entry(p.id.to_string())
                .or_insert(p.default_enabled);
        }
        cfg
    }

    pub fn save_to(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| format!("Create config dir failed: {e}"))?;
        let path = dir.join("config.json");
        let json =
            serde_json::to_string_pretty(self).map_err(|e| format!("Serialize config: {e}"))?;
        fs::write(&path, json).map_err(|e| format!("Write config failed: {e}"))
    }

    pub fn is_plugin_enabled(&self, id: &str) -> bool {
        self.plugins.get(id).copied().unwrap_or(false)
    }

    pub fn set_plugin_enabled(&mut self, id: &str, enabled: bool) {
        self.plugins.insert(id.to_string(), enabled);
    }

    pub fn should_auto_hibernate(&self) -> bool {
        self.game_mode.auto_hibernate && self.is_plugin_enabled("game_mode_hibernate")
    }
}

/// Root BuffCord data folder: `%LOCALAPPDATA%\BuffCord` on Windows.
pub fn data_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("BuffCord");
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        return PathBuf::from(home).join(".buffcord");
    }
    PathBuf::from("buffcord_data")
}

/// Completely wipes all persistent BuffCord data (`config.json`, `accounts.json`, `cache/`,
/// `profiles/`, `sounds/`, icons, etc.) and recreates a clean empty data directory.
pub fn factory_reset_data_dir(dir: &Path) {
    if dir.exists() {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let _ = fs::remove_dir_all(&p);
                } else {
                    let _ = fs::remove_file(&p);
                }
            }
        }
        let _ = fs::remove_dir_all(dir);
    }
    let _ = fs::create_dir_all(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_backfill() {
        let tmp = std::env::temp_dir().join("buffcord_cfg_test_v21");
        let _ = fs::remove_dir_all(&tmp);

        let mut cfg = BuffCordConfig::default();
        cfg.game_mode.hibernate_delay_ms = 2500;
        cfg.game_mode.instant_resume = false;
        cfg.plugins.insert("silent_typing".to_string(), true);
        cfg.quick_css = "body { opacity: 0.99; }".to_string();
        cfg.save_to(&tmp).unwrap();

        let loaded = BuffCordConfig::load_from(&tmp);
        assert_eq!(loaded.game_mode.hibernate_delay_ms, 2500);
        assert!(!loaded.game_mode.instant_resume);
        assert!(loaded.is_plugin_enabled("silent_typing"));
        assert!(loaded.is_plugin_enabled("turbo_cache"));
        assert_eq!(loaded.quick_css, "body { opacity: 0.99; }");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn factory_reset_wipes_all_files_and_dirs() {
        let tmp = std::env::temp_dir().join("buffcord_factory_reset_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("profiles").join("acc_1")).unwrap();
        fs::create_dir_all(tmp.join("cache")).unwrap();
        fs::create_dir_all(tmp.join("sounds")).unwrap();
        fs::write(tmp.join("config.json"), "{}").unwrap();
        fs::write(tmp.join("accounts.json"), "{}").unwrap();
        fs::write(tmp.join("cache").join("acc_1.json"), "{}").unwrap();
        fs::write(tmp.join("profiles").join("acc_1").join("state.bin"), b"abc").unwrap();
        fs::write(tmp.join("sounds").join("discord_ping.wav"), b"RIFF").unwrap();

        factory_reset_data_dir(&tmp);

        assert!(tmp.exists());
        assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0);

        let _ = fs::remove_dir_all(&tmp);
    }
}
