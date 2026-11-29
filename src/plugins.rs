//! Vencord-inspired modular plugin registry for BuffCord.
//! Every plugin can be toggled live from BuffCord Settings without restarting BC.exe.
//! All Discord features (including Quests, Profile Cards, Emojis, Edit Profile, Video & Screen Share)
//! are preserved 100% intact by default.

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

/// Built-in BuffCord plugins (inspired by Vendicated/Vencord's modular design).
pub const BUILTIN_PLUGINS: &[PluginDescriptor] = &[
    PluginDescriptor {
        id: "turbo_cache",
        name: "TurboChannelCache",
        category: "Performance",
        description: "Hover-prefetches channels & user profiles and serves cached responses in sub-millisecond time for instant 0.01s channel switching while keeping every Discord feature intact.",
        default_enabled: true,
        vencord_inspired: false,
    },
    PluginDescriptor {
        id: "no_track",
        name: "NoTrack",
        category: "Privacy",
        description: "Blocks Discord /science analytics, /metrics telemetry, and Sentry overhead while keeping Quests, profiles, and all Discord features working (inspired by Vencord's NoTrack).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "game_mode_hibernate",
        name: "GameModeHibernate",
        category: "Performance",
        description: "Suspends WebView2 to 0% CPU/GPU and trims physical RAM when switching to a game, keeping the pure-Rust Gateway ping daemon active and restoring instantly in 0.01s when you return.",
        default_enabled: true,
        vencord_inspired: false,
    },
    PluginDescriptor {
        id: "web_screen_share_fixes",
        name: "WebScreenShareFixes",
        category: "Voice & Video",
        description: "Fixes stream preview srcObject memory leaks, lifts Chromium video bitrate caps, and enables stereo stream audio (inspired by Vencord's WebScreenShareFixes).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "memory_saver",
        name: "MemorySaver",
        category: "Performance",
        description: "Applies safe CSS layout containment, async image decoding, and offscreen message pruning without breaking profile cards, popouts, or Discord features.",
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
        id: "clear_urls",
        name: "ClearURLs",
        category: "Privacy",
        description: "Automatically strips utm_*, fbclid, si, and other tracking query parameters from links (inspired by Vencord's ClearURLs).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "fav_emoji_first",
        name: "FavEmojiFirst",
        category: "Chat & Emojis",
        description: "Keeps your favorite emojis fast and prioritized in the emoji picker (inspired by Vencord's FavEmojiFirst).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "hide_nitro_upsells",
        name: "HideNitroUpsells",
        category: "Appearance",
        description: "Optional: hides Nitro Gift button and standalone Nitro promo upsells without touching Quests, profile cards, or decorations.",
        default_enabled: false,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "no_reply_mention",
        name: "NoReplyMention",
        category: "Chat & Emojis",
        description: "Automatically turns off @ping when replying to messages (inspired by Vencord's NoReplyMention).",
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
        description: "Injects your custom CSS snippet directly into Discord with zero runtime overhead (inspired by Vencord's QuickCSS).",
        default_enabled: true,
        vencord_inspired: true,
    },
];

/// Returns the default enabled/disabled state map for all built-in plugins.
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
        assert_eq!(map.get("web_screen_share_fixes"), Some(&true));
        assert_eq!(map.get("hide_nitro_upsells"), Some(&false));
    }
}
