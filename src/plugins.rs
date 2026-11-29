//! Vencord-inspired modular plugin registry for BuffCord.
//! Every plugin can be toggled live from BuffCord Settings without restarting BC.exe.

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

/// Built-in BuffCord plugins (inspired by Vendicated/Vencord's clean modular design).
pub const BUILTIN_PLUGINS: &[PluginDescriptor] = &[
    PluginDescriptor {
        id: "ultra_light_strip",
        name: "UltraLightStrip",
        category: "Performance",
        description: "Strips Nitro upsells, Shop, Quests, Gift button, Activity shelf, Avatar Decorations, Profile Effects & heavy GPU blur while keeping Emojis, Profile Editing, Video Calls & Screen Share.",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "no_track",
        name: "NoTrack",
        category: "Privacy",
        description: "Blocks Discord /science analytics, /metrics telemetry, and Sentry crash reporting (inspired by Vencord's NoTrack).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "game_mode_hibernate",
        name: "GameModeHibernate",
        category: "Performance",
        description: "Completely destroys WebView2 when switching to a game or other app, leaving only the ~6 MB pure-Rust Gateway ping daemon (switches to Call-Safe DOM Strip during voice/video calls).",
        default_enabled: true,
        vencord_inspired: false,
    },
    PluginDescriptor {
        id: "web_screen_share_fixes",
        name: "WebScreenShareFixes",
        category: "Voice & Video",
        description: "Fixes stream preview srcObject memory leaks, prefers hardware H.264, raises stream bitrate cap & enables stereo stream audio (inspired by Vencord's WebScreenShareFixes).",
        default_enabled: true,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "memory_saver",
        name: "MemorySaver",
        category: "Performance",
        description: "Prunes excess off-screen message DOM nodes, lazy-decodes images, and pauses animated GIFs/emojis until hover.",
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
        description: "Suppresses outgoing 'is typing...' indicators so others don't see when you type (inspired by Vencord's SilentTyping).",
        default_enabled: false,
        vencord_inspired: true,
    },
    PluginDescriptor {
        id: "compact_mode",
        name: "CompactMode",
        category: "Appearance",
        description: "Tightens chat spacing and trims padding for an ultra-minimal high-density view.",
        default_enabled: false,
        vencord_inspired: false,
    },
    PluginDescriptor {
        id: "quick_css",
        name: "QuickCSS",
        category: "Appearance",
        description: "Injects your custom lightweight CSS snippet directly into Discord (inspired by Vencord's QuickCSS).",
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
        assert_eq!(map.get("ultra_light_strip"), Some(&true));
        assert_eq!(map.get("no_track"), Some(&true));
        assert_eq!(map.get("game_mode_hibernate"), Some(&true));
        assert_eq!(map.get("web_screen_share_fixes"), Some(&true));
    }
}
