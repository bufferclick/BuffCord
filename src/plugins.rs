//! Vencord-inspired native pure-Rust plugin registry for BuffCord.
//! Every plugin toggles live inside BuffCord Settings with zero restart required.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub default_enabled: bool,
    pub vencord_inspired: bool,
}

/// Built-in pure-Rust BuffCord plugins (inspired by Vendicated/Vencord).
pub const BUILTIN_PLUGINS: &[PluginDescriptor] = &[
    PluginDescriptor {
        id: "turbo_cache",
        name: "TurboChannelCache",
        category: "Performance",
        description: "Persists guilds, channels, and recent messages to instant disk + RAM cache for <50ms startup and sub-millisecond channel switching.",
        default_enabled: true,
        vencord_inspired: false,
    },
    PluginDescriptor {
        id: "no_track",
        name: "NoTrack",
        category: "Privacy",
        description: "Never sends Discord /science analytics, /metrics telemetry, or Sentry crash reports while keeping Quests, profiles, and all features intact (inspired by Vencord's NoTrack).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "game_mode_hibernate",
        name: "GameModeStrip",
        category: "Performance",
        description: "Drops backbuffer and non-essential textures and trims working set to ~5-10 MB (0% CPU/GPU) when switching to a game, keeping the live Rust Gateway ping daemon active and restoring in <5ms.",
        default_enabled: true,
        vencord_inspired: false,
    },
    PluginDescriptor {
        id: "web_screen_share_fixes",
        name: "WebScreenShareFixes",
        category: "Voice & Video",
        description: "Lifts stream bitrate to 80 Mbps, enables Opus stereo audio, and fixes srcObject preview leaks inside the on-demand Voice/Video/ScreenShare Call Window (inspired by Vencord's WebScreenShareFixes).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "message_logger",
        name: "MessageLogger",
        category: "Chat",
        description: "Keeps deleted and edited messages visible locally with clean inline markers instead of vanishing from chat (inspired by Vencord's MessageLogger).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "clear_urls",
        name: "ClearURLs",
        category: "Privacy",
        description: "Automatically strips utm_*, fbclid, si, and other tracking query parameters when opening links (inspired by Vencord's ClearURLs).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "memory_saver",
        name: "UltraLowMemory",
        category: "Performance",
        description: "Strictly bounds decoded avatar/attachment cache and chat ring buffers so total RAM stays well under 50 MB even after hours of browsing.",
        default_enabled: true,
        vencord_inspired: false,
    },
    PluginDescriptor {
        id: "call_timer",
        name: "CallTimer",
        category: "Voice & Video",
        description: "Displays a live elapsed timer while connected to a voice or video call (inspired by Vencord's CallTimer).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "hide_blocked",
        name: "HideBlockedMessages",
        category: "Chat",
        description: "Completely hides messages from blocked users without leaving placeholder bars.",
        default_enabled: false,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "no_reply_mention",
        name: "NoReplyMention",
        category: "Chat",
        description: "Defaults @ping to OFF when replying to messages (inspired by Vencord's NoReplyMention).",
        default_enabled: false,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "silent_typing",
        name: "SilentTyping",
        category: "Privacy",
        description: "Suppresses outgoing typing indicators so others do not see when you type (inspired by Vencord's SilentTyping).",
        default_enabled: false,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "compact_mode",
        name: "CompactMode",
        category: "Appearance",
        description: "Tightens chat message vertical spacing for higher density while preserving native Discord styling.",
        default_enabled: false,
        vencord_inspired: false,
    },
    PluginDescriptor {
        id: "quick_css",
        name: "QuickCSS",
        category: "Appearance",
        description: "Live pure-Rust CSS theme engine supporting Discord :root variables and selectors with zero browser overhead (inspired by Vencord's QuickCSS).",
        default_enabled: true,
        vencord_inspired: true,
    },
];

pub fn default_plugin_states() -> BTreeMap<String, bool> {
    BUILTIN_PLUGINS
        .iter()
        .map(|p| (p.id.to_string(), p.default_enabled))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_plugin_ids_unique() {
        let map = default_plugin_states();
        assert_eq!(map.len(), BUILTIN_PLUGINS.len());
        assert_eq!(map.get("turbo_cache"), Some(&true));
        assert_eq!(map.get("no_track"), Some(&true));
        assert_eq!(map.get("game_mode_hibernate"), Some(&true));
        assert_eq!(map.get("message_logger"), Some(&true));
        assert_eq!(map.get("quick_css"), Some(&true));
    }
}
