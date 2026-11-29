//! Typed IPC messages exchanged between the BuffCord JS runtime / Welcome UI and Rust backend.

use crate::accounts::PublicAccountInfo;
use crate::config::BuffCordConfig;
use crate::memory::MemoryStats;
use crate::plugins::PluginDescriptor;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    /// Request full state snapshot (accounts, config, plugins, live RAM stats).
    GetState,
    /// Start adding a new Discord account in an isolated WebView2 profile.
    AddAccount,
    /// Switch to an existing saved account by profile_id.
    SwitchAccount { profile_id: String },
    /// Remove a saved account and wipe its local profile folder.
    RemoveAccount { profile_id: String },
    /// Open the BuffCord Welcome / Account Manager screen.
    OpenLauncher,
    /// Reports authenticated Discord user info detected inside the Discord webview.
    AccountDetected {
        user_id: String,
        username: String,
        global_name: Option<String>,
        avatar: Option<String>,
        token: Option<String>,
    },
    /// Updates only the session token for the active profile (for Game Mode ping daemon).
    TokenCaptured { token: String },
    /// Caches Discord's official `message1` notification WAV decoded in the webview.
    CachePingSound { wav_base64: String },
    /// Toggle a Vencord-inspired plugin on/off.
    TogglePlugin { plugin_id: String, enabled: bool },
    /// Save Game Mode configuration fields.
    UpdateGameMode {
        auto_hibernate: bool,
        instant_resume: bool,
        hibernate_delay_ms: u64,
        close_to_tray: bool,
        play_ping_sound: bool,
        show_toast_notifications: bool,
        alert_on_everyone: bool,
        flash_taskbar_on_ping: bool,
    },
    /// Save custom QuickCSS snippet.
    SaveQuickCss { css: String },
    /// Reports whether the user is currently in an active voice/video/screen-share call.
    CallStateChanged { in_call: bool },
    /// Temporarily pauses auto-hibernate while a file/screen picker dialog is active.
    DialogGuard { active: bool },
    /// Manually trigger immediate Game Mode Strip right now.
    TriggerHibernateNow,
    /// Test the default Discord ping notification sound & toast.
    TestPingNotification,
    /// Open an external URL in the user's system browser.
    OpenExternal { url: String },
}

#[derive(Debug, Serialize)]
pub struct StateSnapshot {
    pub version: &'static str,
    pub active_profile_id: Option<String>,
    pub accounts: Vec<PublicAccountInfo>,
    pub config: BuffCordConfig,
    pub plugin_catalog: &'static [PluginDescriptor],
    pub ram: MemoryStats,
    pub in_call: bool,
    pub auto_hibernate_active: bool,
    pub has_cached_discord_ping: bool,
}
