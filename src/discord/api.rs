//! Pure-Rust Discord REST API v9 client (`reqwest` over `rustls-tls`, zero OpenSSL, zero telemetry).

use crate::discord::{
    parse_user_settings_proto_guild_folders, safe_prefix, DiscordAttachment, DiscordChannel,
    DiscordEmbed, DiscordEmbedField, DiscordGuild, DiscordMessage, DiscordProfile, DiscordQuest,
    DiscordReaction, DiscordRole, DiscordUser, GuildFolder, MediaGalleryItem, MessageComponent,
    MessageReplyPreview, Relationship, SelectOption, UnfurledMediaItem,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

const API_BASE: &str = "https://discord.com/api/v9";
const CLIENT_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static SUPER_PROPS_B64: OnceLock<String> = OnceLock::new();

pub fn client() -> &'static reqwest::Client {
    HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_max_idle_per_host(6)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()
            .expect("reqwest rustls client")
    })
}

pub fn super_properties_b64() -> &'static str {
    SUPER_PROPS_B64.get_or_init(|| {
        let props = json!({
            "os": "Windows",
            "browser": "Chrome",
            "device": "",
            "system_locale": "en-US",
            "browser_user_agent": CLIENT_UA,
            "browser_version": "131.0.0.0",
            "os_version": "10",
            "referrer": "",
            "referring_domain": "",
            "referrer_current": "",
            "referring_domain_current": "",
            "release_channel": "stable",
            "client_build_number": 351_240,
            "client_event_source": Value::Null
        });
        BASE64.encode(props.to_string().as_bytes())
    })
}

fn auth_headers(token: Option<&str>) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(USER_AGENT, HeaderValue::from_static(CLIENT_UA));
    if let Ok(sp) = HeaderValue::from_str(super_properties_b64()) {
        h.insert("X-Super-Properties", sp);
    }
    h.insert("X-Discord-Locale", HeaderValue::from_static("en-US"));
    if let Some(tok) = token {
        if let Ok(val) = HeaderValue::from_str(tok) {
            h.insert(AUTHORIZATION, val);
        }
    }
    h
}

pub fn parse_user(v: &Value) -> DiscordUser {
    DiscordUser {
        id: v.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
        username: v
            .get("username")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
        global_name: v
            .get("global_name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        avatar: v.get("avatar").and_then(Value::as_str).map(str::to_string),
        bot: v.get("bot").and_then(Value::as_bool).unwrap_or(false),
        accent_color: v
            .get("accent_color")
            .and_then(Value::as_u64)
            .map(|c| c as u32),
        banner: v.get("banner").and_then(Value::as_str).map(str::to_string),
        public_flags: v.get("public_flags").and_then(Value::as_u64).unwrap_or(0),
    }
}

pub fn parse_channel(v: &Value, guild_id: Option<&str>) -> DiscordChannel {
    let recipients = v
        .get("recipients")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(parse_user).collect())
        .unwrap_or_default();

    DiscordChannel {
        id: v.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
        guild_id: v
            .get("guild_id")
            .and_then(Value::as_str)
            .or(guild_id)
            .map(str::to_string),
        kind: v.get("type").and_then(Value::as_u64).unwrap_or(0) as u8,
        name: v.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
        topic: v
            .get("topic")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        position: v.get("position").and_then(Value::as_i64).unwrap_or(0) as i32,
        parent_id: v
            .get("parent_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        last_message_id: v
            .get("last_message_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        recipients,
    }
}

pub fn parse_role(v: &Value) -> DiscordRole {
    DiscordRole {
        id: v.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
        name: v.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
        color: v.get("color").and_then(Value::as_u64).unwrap_or(0) as u32,
        position: v.get("position").and_then(Value::as_i64).unwrap_or(0) as i32,
        hoist: v.get("hoist").and_then(Value::as_bool).unwrap_or(false),
    }
}

pub fn parse_guild(v: &Value) -> DiscordGuild {
    let id = v.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    let props = v.get("properties").unwrap_or(v);
    let name = props
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Server")
        .to_string();
    let icon = props.get("icon").and_then(Value::as_str).map(str::to_string);

    let mut roles = HashMap::new();
    if let Some(arr) = v.get("roles").and_then(Value::as_array) {
        for r in arr {
            let role = parse_role(r);
            if !role.id.is_empty() {
                roles.insert(role.id.clone(), role);
            }
        }
    }

    let mut channels = Vec::new();
    if let Some(arr) = v.get("channels").and_then(Value::as_array) {
        for c in arr {
            let ch = parse_channel(c, Some(&id));
            if !ch.id.is_empty() {
                channels.push(ch);
            }
        }
    }
    channels.sort_by_key(|c| c.position);

    let mut voice_members: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(vs) = v.get("voice_states").and_then(Value::as_array) {
        for s in vs {
            if let (Some(cid), Some(uid)) = (
                s.get("channel_id").and_then(Value::as_str),
                s.get("user_id").and_then(Value::as_str),
            ) {
                voice_members
                    .entry(cid.to_string())
                    .or_default()
                    .push(uid.to_string());
            }
        }
    }

    let mut member_roles = HashMap::new();
    let mut member_nicks = HashMap::new();
    if let Some(members) = v.get("members").and_then(Value::as_array) {
        for m in members {
            let uid = m
                .get("user")
                .and_then(|u| u.get("id"))
                .or_else(|| m.get("user_id"))
                .and_then(Value::as_str);
            if let Some(uid) = uid {
                if let Some(rids) = m.get("roles").and_then(Value::as_array) {
                    member_roles.insert(
                        uid.to_string(),
                        rids.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect(),
                    );
                }
                if let Some(nick) = m.get("nick").and_then(Value::as_str) {
                    if !nick.is_empty() {
                        member_nicks.insert(uid.to_string(), nick.to_string());
                    }
                }
            }
        }
    }

    DiscordGuild {
        id,
        name,
        icon,
        channels,
        roles,
        member_count: v.get("member_count").and_then(Value::as_u64).unwrap_or(0),
        voice_members,
        member_roles,
        member_nicks,
    }
}

fn parse_unfurled_media(v: &Value) -> UnfurledMediaItem {
    UnfurledMediaItem {
        url: v.get("url").and_then(Value::as_str).unwrap_or_default().to_string(),
        proxy_url: v
            .get("proxy_url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        content_type: v
            .get("content_type")
            .and_then(Value::as_str)
            .map(str::to_string),
        width: v.get("width").and_then(Value::as_u64).map(|n| n as u32),
        height: v.get("height").and_then(Value::as_u64).map(|n| n as u32),
    }
}

pub fn parse_components(v: Option<&Value>) -> Vec<MessageComponent> {
    let Some(arr) = v.and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter().filter_map(|c| parse_component(c, 0)).collect()
}

fn parse_component(v: &Value, depth: u8) -> Option<MessageComponent> {
    // Guard against pathological nesting depth
    if depth > 8 {
        return None;
    }
    let kind = v.get("type").and_then(Value::as_u64)?;
    match kind {
        1 => {
            let children = v
                .get("components")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| parse_component(c, depth + 1))
                        .collect()
                })
                .unwrap_or_default();
            Some(MessageComponent::ActionRow {
                components: children,
            })
        }
        2 => {
            let style = v.get("style").and_then(Value::as_u64).unwrap_or(2) as u8;
            let label = v
                .get("label")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let emoji_name = v
                .get("emoji")
                .and_then(|e| e.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let url = v
                .get("url")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let disabled = v.get("disabled").and_then(Value::as_bool).unwrap_or(false);
            Some(MessageComponent::Button {
                style,
                label,
                emoji_name,
                url,
                disabled,
            })
        }
        3 | 5 | 6 | 7 | 8 => {
            let placeholder = v
                .get("placeholder")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let disabled = v.get("disabled").and_then(Value::as_bool).unwrap_or(false);
            let options = v
                .get("options")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|o| SelectOption {
                            label: o
                                .get("label")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                            description: o
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            default: o.get("default").and_then(Value::as_bool).unwrap_or(false),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(MessageComponent::SelectMenu {
                placeholder,
                options,
                disabled,
            })
        }
        9 => {
            let children = v
                .get("components")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| parse_component(c, depth + 1))
                        .collect()
                })
                .unwrap_or_default();
            let accessory = v
                .get("accessory")
                .and_then(|a| parse_component(a, depth + 1))
                .map(Box::new);
            Some(MessageComponent::Section {
                components: children,
                accessory,
            })
        }
        10 => {
            let content = v
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            Some(MessageComponent::TextDisplay { content })
        }
        11 => {
            let media = v
                .get("media")
                .map(parse_unfurled_media)
                .unwrap_or_default();
            let description = v
                .get("description")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let spoiler = v.get("spoiler").and_then(Value::as_bool).unwrap_or(false);
            Some(MessageComponent::Thumbnail {
                media,
                description,
                spoiler,
            })
        }
        12 => {
            let items = v
                .get("items")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|item| MediaGalleryItem {
                            media: item
                                .get("media")
                                .map(parse_unfurled_media)
                                .unwrap_or_default(),
                            description: item
                                .get("description")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string),
                            spoiler: item
                                .get("spoiler")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(MessageComponent::MediaGallery { items })
        }
        13 => {
            let file = v.get("file").map(parse_unfurled_media).unwrap_or_default();
            let name = v
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let size = v.get("size").and_then(Value::as_u64);
            let spoiler = v.get("spoiler").and_then(Value::as_bool).unwrap_or(false);
            Some(MessageComponent::File {
                file,
                name,
                size,
                spoiler,
            })
        }
        14 => {
            let divider = v.get("divider").and_then(Value::as_bool).unwrap_or(true);
            let spacing = v.get("spacing").and_then(Value::as_u64).unwrap_or(1) as u8;
            Some(MessageComponent::Separator { divider, spacing })
        }
        17 => {
            let children = v
                .get("components")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| parse_component(c, depth + 1))
                        .collect()
                })
                .unwrap_or_default();
            let accent_color = v
                .get("accent_color")
                .and_then(Value::as_u64)
                .map(|c| c as u32);
            let spoiler = v.get("spoiler").and_then(Value::as_bool).unwrap_or(false);
            Some(MessageComponent::Container {
                components: children,
                accent_color,
                spoiler,
            })
        }
        _ => None,
    }
}

pub fn parse_message(v: &Value, self_user_id: &str) -> DiscordMessage {
    let author = v.get("author").map(parse_user).unwrap_or_default();

    let attachments = v
        .get("attachments")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|a| DiscordAttachment {
                    id: a.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
                    filename: a
                        .get("filename")
                        .and_then(Value::as_str)
                        .unwrap_or("file")
                        .to_string(),
                    url: a.get("url").and_then(Value::as_str).unwrap_or_default().to_string(),
                    proxy_url: a
                        .get("proxy_url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    content_type: a
                        .get("content_type")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    size: a.get("size").and_then(Value::as_u64).unwrap_or(0),
                    width: a.get("width").and_then(Value::as_u64).map(|n| n as u32),
                    height: a.get("height").and_then(Value::as_u64).map(|n| n as u32),
                })
                .collect()
        })
        .unwrap_or_default();

    let embeds = v
        .get("embeds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|e| DiscordEmbed {
                    title: e.get("title").and_then(Value::as_str).map(str::to_string),
                    description: e
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    url: e.get("url").and_then(Value::as_str).map(str::to_string),
                    color: e.get("color").and_then(Value::as_u64).map(|c| c as u32),
                    author_name: e
                        .get("author")
                        .and_then(|a| a.get("name"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    author_url: e
                        .get("author")
                        .and_then(|a| a.get("url"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    author_icon_url: e
                        .get("author")
                        .and_then(|a| a.get("proxy_icon_url").or_else(|| a.get("icon_url")))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    provider_name: e
                        .get("provider")
                        .and_then(|p| p.get("name"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    footer_text: e
                        .get("footer")
                        .and_then(|f| f.get("text"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    footer_icon_url: e
                        .get("footer")
                        .and_then(|f| f.get("proxy_icon_url").or_else(|| f.get("icon_url")))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    timestamp: e
                        .get("timestamp")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    image_url: e
                        .get("image")
                        .and_then(|i| i.get("proxy_url").or_else(|| i.get("url")))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    thumbnail_url: e
                        .get("thumbnail")
                        .and_then(|i| i.get("proxy_url").or_else(|| i.get("url")))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    fields: e
                        .get("fields")
                        .and_then(Value::as_array)
                        .map(|fs| {
                            fs.iter()
                                .map(|f| DiscordEmbedField {
                                    name: f
                                        .get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_string(),
                                    value: f
                                        .get("value")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_string(),
                                    inline: f
                                        .get("inline")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false),
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();

    let reactions = v
        .get("reactions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|r| DiscordReaction {
                    emoji_name: r
                        .get("emoji")
                        .and_then(|e| e.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                        .to_string(),
                    emoji_id: r
                        .get("emoji")
                        .and_then(|e| e.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    count: r.get("count").and_then(Value::as_u64).unwrap_or(1) as u32,
                    me: r.get("me").and_then(Value::as_bool).unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();

    let reply_to = v.get("referenced_message").and_then(|rm| {
        if rm.is_null() {
            return None;
        }
        let r_author = rm.get("author").map(parse_user).unwrap_or_default();
        let mut r_content = rm
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .replace('\n', " ");
        if r_content.is_empty() {
            r_content = "[Attachment or embed]".to_string();
        }
        Some(MessageReplyPreview {
            id: rm.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
            author_name: r_author.display_name().to_string(),
            content: r_content.chars().take(90).collect(),
        })
    });

    let mention_everyone = v
        .get("mention_everyone")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let direct_mention = !self_user_id.is_empty()
        && v.get("mentions")
            .and_then(Value::as_array)
            .is_some_and(|arr| {
                arr.iter()
                    .any(|u| u.get("id").and_then(Value::as_str) == Some(self_user_id))
            });

    let components = parse_components(v.get("components"));
    let flags = v.get("flags").and_then(Value::as_u64).unwrap_or(0);

    DiscordMessage {
        id: v.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
        channel_id: v
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        guild_id: v.get("guild_id").and_then(Value::as_str).map(str::to_string),
        author,
        content: v
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        timestamp: v
            .get("timestamp")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        edited_timestamp: v
            .get("edited_timestamp")
            .and_then(Value::as_str)
            .map(str::to_string),
        attachments,
        embeds,
        components,
        flags,
        reactions,
        reply_to,
        mentions_me: mention_everyone || direct_mention,
        deleted_locally: false,
        previous_contents: Vec::new(),
    }
}

pub async fn fetch_me(token: &str) -> Result<DiscordUser, String> {
    let resp = client()
        .get(format!("{API_BASE}/users/@me"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| format!("Network error: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Auth failed (HTTP {})", resp.status().as_u16()));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(parse_user(&val))
}

/// Fast REST hydration for server list (runs in parallel with Gateway handshake).
pub async fn fetch_guilds(token: &str) -> Result<Vec<DiscordGuild>, String> {
    let resp = client()
        .get(format!("{API_BASE}/users/@me/guilds"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| format!("Network error: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let arr: Vec<Value> = resp.json().await.map_err(|e| e.to_string())?;
    Ok(arr.iter().map(parse_guild).collect())
}

/// Fast REST hydration for a single server's channel list when clicked before Gateway READY finishes.
pub async fn fetch_guild_channels(
    token: &str,
    guild_id: &str,
) -> Result<Vec<DiscordChannel>, String> {
    let resp = client()
        .get(format!("{API_BASE}/guilds/{guild_id}/channels"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| format!("Network error: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let arr: Vec<Value> = resp.json().await.map_err(|e| e.to_string())?;
    let mut channels: Vec<DiscordChannel> = arr
        .iter()
        .map(|c| parse_channel(c, Some(guild_id)))
        .collect();
    channels.sort_by_key(|c| c.position);
    Ok(channels)
}

/// Fast REST hydration for Direct Message channels.
pub async fn fetch_dm_channels(token: &str) -> Result<Vec<DiscordChannel>, String> {
    let resp = client()
        .get(format!("{API_BASE}/users/@me/channels"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| format!("Network error: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let arr: Vec<Value> = resp.json().await.map_err(|e| e.to_string())?;
    let mut dms: Vec<DiscordChannel> = arr.iter().map(|c| parse_channel(c, None)).collect();
    dms.sort_by(|a, b| {
        let la = a
            .last_message_id
            .as_deref()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let lb = b
            .last_message_id
            .as_deref()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        lb.cmp(&la)
    });
    Ok(dms)
}

/// Fast REST hydration for friends / relationships.
pub async fn fetch_relationships(token: &str) -> Result<Vec<Relationship>, String> {
    let resp = client()
        .get(format!("{API_BASE}/users/@me/relationships"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| format!("Network error: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let arr: Vec<Value> = resp.json().await.map_err(|e| e.to_string())?;
    let mut rels = Vec::new();
    for r in &arr {
        let user_val = r.get("user").unwrap_or(r);
        let user = parse_user(user_val);
        let id = r
            .get("id")
            .and_then(|x| x.as_str())
            .unwrap_or(&user.id)
            .to_string();
        let kind = r.get("type").and_then(|x| x.as_u64()).unwrap_or(0) as u8;
        if !id.is_empty() {
            rels.push(Relationship { id, kind, user });
        }
    }
    Ok(rels)
}

/// Fast REST hydration for user's exact Discord server order & folders (`PreloadedUserSettings`).
pub async fn fetch_guild_folders(token: &str) -> Result<Vec<GuildFolder>, String> {
    let resp = client()
        .get(format!("{API_BASE}/users/@me/settings-proto/1"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| format!("Network error: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    let b64 = val
        .get("settings")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(parse_user_settings_proto_guild_folders(b64))
}

pub async fn fetch_messages(
    token: &str,
    channel_id: &str,
    before: Option<&str>,
    limit: u8,
    self_user_id: &str,
) -> Result<Vec<DiscordMessage>, String> {
    let mut url = format!("{API_BASE}/channels/{channel_id}/messages?limit={limit}");
    if let Some(b) = before {
        url.push_str("&before=");
        url.push_str(b);
    }

    for attempt in 0..2 {
        let resp = client()
            .get(&url)
            .headers(auth_headers(Some(token)))
            .send()
            .await
            .map_err(|e| format!("Network error: {e}"))?;

        let status = resp.status();
        if status.as_u16() == 429 && attempt == 0 {
            let body: Value = resp.json().await.unwrap_or(Value::Null);
            let retry_secs = body
                .get("retry_after")
                .and_then(Value::as_f64)
                .unwrap_or(1.0)
                .clamp(0.25, 3.0);
            tokio::time::sleep(Duration::from_secs_f64(retry_secs)).await;
            continue;
        }

        if status.as_u16() == 403 {
            return Err("No permission to view this channel (HTTP 403)".to_string());
        }
        if status.as_u16() == 404 {
            return Err("Channel not found (HTTP 404)".to_string());
        }
        if !status.is_success() {
            return Err(format!("Failed to load messages (HTTP {})", status.as_u16()));
        }

        let arr: Vec<Value> = resp.json().await.map_err(|e| e.to_string())?;
        let mut msgs: Vec<DiscordMessage> = arr
            .iter()
            .map(|v| parse_message(v, self_user_id))
            .collect();
        // Discord returns newest-first; flip to chronological order
        msgs.reverse();
        return Ok(msgs);
    }

    Err("Rate limited by Discord (HTTP 429) — please retry".to_string())
}

pub async fn send_message(
    token: &str,
    channel_id: &str,
    content: &str,
    reply_to: Option<&str>,
    ping_reply: bool,
    attachment: Option<(String, Vec<u8>)>,
    self_user_id: &str,
) -> Result<DiscordMessage, String> {
    let url = format!("{API_BASE}/channels/{channel_id}/messages");
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let nonce = now_ms.saturating_sub(1_420_070_400_000) << 22;
    let mut payload = json!({
        "content": content,
        "nonce": nonce.to_string(),
        "tts": false,
        "flags": 0
    });
    if let Some(ref_id) = reply_to {
        payload["message_reference"] = json!({
            "message_id": ref_id,
            "channel_id": channel_id,
            "fail_if_not_exists": false
        });
        payload["allowed_mentions"] = json!({
            "parse": ["users", "roles", "everyone"],
            "replied_user": ping_reply
        });
    }

    let resp = if let Some((filename, bytes)) = attachment {
        let form = reqwest::multipart::Form::new()
            .text("payload_json", payload.to_string())
            .part(
                "files[0]",
                reqwest::multipart::Part::bytes(bytes).file_name(filename),
            );
        client()
            .post(url)
            .headers(auth_headers(Some(token)))
            .multipart(form)
            .send()
            .await
            .map_err(|e| e.to_string())?
    } else {
        client()
            .post(url)
            .headers(auth_headers(Some(token)))
            .header(CONTENT_TYPE, "application/json")
            .json(&payload)
            .send()
            .await
            .map_err(|e| e.to_string())?
    };

    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        let txt = resp.text().await.unwrap_or_default();
        return Err(format!("Send failed (HTTP {code}): {txt}"));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(parse_message(&val, self_user_id))
}

pub async fn edit_message(
    token: &str,
    channel_id: &str,
    message_id: &str,
    content: &str,
) -> Result<(), String> {
    let resp = client()
        .patch(format!("{API_BASE}/channels/{channel_id}/messages/{message_id}"))
        .headers(auth_headers(Some(token)))
        .json(&json!({ "content": content }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Edit failed (HTTP {})", resp.status().as_u16()));
    }
    Ok(())
}

pub async fn delete_message(token: &str, channel_id: &str, message_id: &str) -> Result<(), String> {
    let resp = client()
        .delete(format!("{API_BASE}/channels/{channel_id}/messages/{message_id}"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Delete failed (HTTP {})", resp.status().as_u16()));
    }
    Ok(())
}

pub async fn toggle_reaction(
    token: &str,
    channel_id: &str,
    message_id: &str,
    emoji_key: &str,
    add: bool,
) -> Result<(), String> {
    let encoded = percent_encode_uri(emoji_key);
    let url = format!("{API_BASE}/channels/{channel_id}/messages/{message_id}/reactions/{encoded}/@me");
    let req = if add {
        client().put(url)
    } else {
        client().delete(url)
    };
    let resp = req
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Reaction failed (HTTP {})", resp.status().as_u16()));
    }
    Ok(())
}

pub async fn ack_message(token: &str, channel_id: &str, message_id: &str) {
    let _ = client()
        .post(format!("{API_BASE}/channels/{channel_id}/messages/{message_id}/ack"))
        .headers(auth_headers(Some(token)))
        .json(&json!({ "token": Value::Null }))
        .send()
        .await;
}

pub async fn trigger_typing(token: &str, channel_id: &str) {
    let _ = client()
        .post(format!("{API_BASE}/channels/{channel_id}/typing"))
        .headers(auth_headers(Some(token)))
        .send()
        .await;
}

pub async fn fetch_user_profile(
    token: &str,
    user_id: &str,
    guild_id: Option<&str>,
    guild_roles_map: HashMap<String, DiscordRole>,
    guild_names_map: HashMap<String, String>,
) -> Result<DiscordProfile, String> {
    let mut url = format!(
        "{API_BASE}/users/{user_id}/profile?with_mutual_guilds=true&with_mutual_friends_count=true"
    );
    if let Some(gid) = guild_id {
        url.push_str("&guild_id=");
        url.push_str(gid);
    }

    let resp = client()
        .get(&url)
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("Profile HTTP {}", resp.status().as_u16()));
    }

    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    let user = val.get("user").map(parse_user).unwrap_or_default();
    let up = val.get("user_profile");
    let gmp = val.get("guild_member_profile");

    let bio = gmp
        .and_then(|p| p.get("bio"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| up.and_then(|p| p.get("bio")).and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();

    let pronouns = gmp
        .and_then(|p| p.get("pronouns"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| up.and_then(|p| p.get("pronouns")).and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();

    let banner = gmp
        .and_then(|p| p.get("banner"))
        .and_then(Value::as_str)
        .or_else(|| up.and_then(|p| p.get("banner")).and_then(Value::as_str))
        .or(user.banner.as_deref())
        .map(str::to_string);

    let accent_color = up
        .and_then(|p| p.get("accent_color"))
        .and_then(Value::as_u64)
        .map(|c| c as u32)
        .or(user.accent_color);

    let premium_since = val
        .get("premium_since")
        .and_then(Value::as_str)
        .map(str::to_string);

    let gm = val.get("guild_member");
    let guild_nick = gm
        .and_then(|m| m.get("nick"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let guild_joined_at = gm
        .and_then(|m| m.get("joined_at"))
        .and_then(Value::as_str)
        .map(str::to_string);

    let mut guild_roles: Vec<DiscordRole> = gm
        .and_then(|m| m.get("roles"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter_map(|rid| guild_roles_map.get(rid).cloned())
                .collect()
        })
        .unwrap_or_default();
    guild_roles.sort_by_key(|a| std::cmp::Reverse(a.position));

    let mutual_guilds = val
        .get("mutual_guilds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|mg| {
                    let id = mg.get("id").and_then(Value::as_str)?;
                    let name = guild_names_map
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| format!("Server {}", safe_prefix(id, 6)));
                    Some((id.to_string(), name))
                })
                .collect()
        })
        .unwrap_or_default();

    let mutual_friends_count = val
        .get("mutual_friends_count")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;

    Ok(DiscordProfile {
        user,
        bio,
        pronouns,
        banner,
        accent_color,
        premium_since,
        guild_nick,
        guild_joined_at,
        guild_roles,
        mutual_guilds,
        mutual_friends_count,
        loading: false,
        error: None,
    })
}

pub async fn open_dm(token: &str, recipient_id: &str) -> Result<DiscordChannel, String> {
    let url = format!("{API_BASE}/users/@me/channels");
    let payloads = [
        json!({ "recipients": [recipient_id] }),
        json!({ "recipient_id": recipient_id }),
    ];
    let mut last_err = String::from("Open DM failed");
    for body in payloads {
        let resp = client()
            .post(&url)
            .headers(auth_headers(Some(token)))
            .header(CONTENT_TYPE, "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if resp.status().is_success() {
            let val: Value = resp.json().await.map_err(|e| e.to_string())?;
            return Ok(parse_channel(&val, None));
        }
        last_err = format!("Open DM HTTP {}", resp.status().as_u16());
    }
    Err(last_err)
}

pub async fn fetch_pins(
    token: &str,
    channel_id: &str,
    self_user_id: &str,
) -> Result<Vec<DiscordMessage>, String> {
    let resp = client()
        .get(format!("{API_BASE}/channels/{channel_id}/pins"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Pins HTTP {}", resp.status().as_u16()));
    }
    let arr: Vec<Value> = resp.json().await.map_err(|e| e.to_string())?;
    Ok(arr.iter().map(|v| parse_message(v, self_user_id)).collect())
}

pub async fn search_messages(
    token: &str,
    guild_id: Option<&str>,
    channel_id: &str,
    query: &str,
    self_user_id: &str,
) -> Result<Vec<DiscordMessage>, String> {
    let encoded = percent_encode_uri(query);
    let url = match guild_id {
        Some(gid) => format!("{API_BASE}/guilds/{gid}/messages/search?content={encoded}"),
        None => format!("{API_BASE}/channels/{channel_id}/messages/search?content={encoded}"),
    };
    let resp = client()
        .get(url)
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Search HTTP {}", resp.status().as_u16()));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    if let Some(groups) = val.get("messages").and_then(Value::as_array) {
        for group in groups {
            if let Some(arr) = group.as_array() {
                for m in arr {
                    if m.get("hit").and_then(Value::as_bool).unwrap_or(false) {
                        results.push(parse_message(m, self_user_id));
                    }
                }
            }
        }
    }
    Ok(results)
}

pub async fn fetch_quests(token: &str) -> Result<Vec<DiscordQuest>, String> {
    let resp = client()
        .get(format!("{API_BASE}/quests/@me"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Quests HTTP {}", resp.status().as_u16()));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    if let Some(arr) = val.get("quests").and_then(Value::as_array) {
        for q in arr {
            let id = q.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            let cfg = q.get("config");
            let msgs = cfg.and_then(|c| c.get("messages"));
            let title = msgs
                .and_then(|m| m.get("quest_name"))
                .and_then(Value::as_str)
                .unwrap_or("Discord Quest")
                .to_string();
            let game_title = msgs
                .and_then(|m| m.get("game_title"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let reward_name = cfg
                .and_then(|c| c.get("rewards_config"))
                .and_then(|r| r.get("rewards"))
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|r| r.get("messages"))
                .and_then(|m| m.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("Quest Reward")
                .to_string();
            let us = q.get("user_status");
            let enrolled = us
                .and_then(|s| s.get("enrolled_at"))
                .and_then(Value::as_str)
                .is_some();
            let completed = us
                .and_then(|s| s.get("completed_at"))
                .and_then(Value::as_str)
                .is_some();
            let progress_pct = if completed {
                100.0
            } else {
                us.and_then(|s| s.get("stream_progress_seconds"))
                    .and_then(Value::as_f64)
                    .map(|sec| ((sec / 900.0) * 100.0).clamp(0.0, 99.0) as f32)
                    .unwrap_or(0.0)
            };
            out.push(DiscordQuest {
                id,
                title,
                game_title,
                reward_name,
                enrolled,
                completed,
                progress_pct,
            });
        }
    }
    Ok(out)
}

pub async fn update_own_profile(
    token: &str,
    global_name: &str,
    bio: &str,
    pronouns: &str,
) -> Result<(), String> {
    let r1 = client()
        .patch(format!("{API_BASE}/users/@me"))
        .headers(auth_headers(Some(token)))
        .json(&json!({ "global_name": global_name }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r1.status().is_success() {
        return Err(format!("Name update failed (HTTP {})", r1.status().as_u16()));
    }
    let r2 = client()
        .patch(format!("{API_BASE}/users/@me/profile"))
        .headers(auth_headers(Some(token)))
        .json(&json!({ "bio": bio, "pronouns": pronouns }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r2.status().is_success() {
        return Err(format!("Bio update failed (HTTP {})", r2.status().as_u16()));
    }
    Ok(())
}

pub async fn accept_friend(token: &str, user_id: &str) -> Result<(), String> {
    let resp = client()
        .put(format!("{API_BASE}/users/@me/relationships/{user_id}"))
        .headers(auth_headers(Some(token)))
        .json(&json!({}))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    Ok(())
}

pub async fn remove_relationship(token: &str, user_id: &str) -> Result<(), String> {
    let resp = client()
        .delete(format!("{API_BASE}/users/@me/relationships/{user_id}"))
        .headers(auth_headers(Some(token)))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub enum LoginOutcome {
    Success(String),
    MfaRequired { ticket: String },
    CaptchaRequired,
    Error(String),
}

pub async fn login_email_password(login: &str, password: &str) -> LoginOutcome {
    let resp = match client()
        .post(format!("{API_BASE}/auth/login"))
        .headers(auth_headers(None))
        .json(&json!({
            "login": login,
            "password": password,
            "undelete": false,
            "login_source": Value::Null,
            "gift_code_sku_id": Value::Null
        }))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return LoginOutcome::Error(format!("Network error: {e}")),
    };

    let status = resp.status();
    let val: Value = match resp.json().await {
        Ok(v) => v,
        Err(e) => return LoginOutcome::Error(format!("Invalid response (HTTP {}): {e}", status.as_u16())),
    };

    if let Some(tok) = val.get("token").and_then(Value::as_str) {
        if !tok.is_empty() {
            return LoginOutcome::Success(tok.to_string());
        }
    }
    if val.get("mfa").and_then(Value::as_bool).unwrap_or(false) {
        if let Some(ticket) = val.get("ticket").and_then(Value::as_str) {
            return LoginOutcome::MfaRequired {
                ticket: ticket.to_string(),
            };
        }
    }
    if val.get("captcha_key").is_some() {
        return LoginOutcome::CaptchaRequired;
    }

    let msg = val
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Invalid email or password")
        .to_string();
    LoginOutcome::Error(msg)
}

pub async fn login_mfa_totp(ticket: &str, code: &str) -> Result<String, String> {
    let resp = client()
        .post(format!("{API_BASE}/auth/mfa/totp"))
        .headers(auth_headers(None))
        .json(&json!({
            "code": code.trim(),
            "ticket": ticket,
            "login_source": Value::Null,
            "gift_code_sku_id": Value::Null
        }))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    if let Some(tok) = val.get("token").and_then(Value::as_str) {
        if !tok.is_empty() {
            return Ok(tok.to_string());
        }
    }
    Err(val
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Invalid 2FA code")
        .to_string())
}

fn percent_encode_uri(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b':') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_components_v2_container_section_gallery_file_separator() {
        let payload = json!({
            "id": "12345",
            "channel_id": "67890",
            "flags": 32768,
            "author": { "id": "1", "username": "bot", "bot": true },
            "content": "",
            "timestamp": "2026-11-29T12:00:00.000000+00:00",
            "components": [
                {
                    "type": 17,
                    "accent_color": 5793266,
                    "spoiler": false,
                    "components": [
                        {
                            "type": 9,
                            "components": [
                                { "type": 10, "content": "## Release v3.2.0" },
                                { "type": 10, "content": "Zero crashes & Components V2!" }
                            ],
                            "accessory": {
                                "type": 11,
                                "media": { "url": "https://cdn.discordapp.com/icons/1/a.png" },
                                "description": "Icon",
                                "spoiler": false
                            }
                        },
                        { "type": 14, "divider": true, "spacing": 2 },
                        {
                            "type": 12,
                            "items": [
                                {
                                    "media": { "url": "https://cdn.discordapp.com/a.png", "width": 640, "height": 360 },
                                    "description": "Screenshot",
                                    "spoiler": true
                                }
                            ]
                        },
                        {
                            "type": 13,
                            "file": { "url": "https://cdn.discordapp.com/report.pdf" },
                            "name": "report.pdf",
                            "size": 102400
                        },
                        {
                            "type": 1,
                            "components": [
                                { "type": 2, "style": 5, "label": "Docs", "url": "https://discord.com" }
                            ]
                        }
                    ]
                }
            ]
        });

        let msg = parse_message(&payload, "99");
        assert_eq!(msg.flags, 1 << 15);
        assert_eq!(msg.components.len(), 1);
        match &msg.components[0] {
            MessageComponent::Container {
                accent_color,
                components,
                ..
            } => {
                assert_eq!(*accent_color, Some(5793266));
                assert_eq!(components.len(), 5);
                assert!(matches!(components[0], MessageComponent::Section { .. }));
                assert!(matches!(
                    components[1],
                    MessageComponent::Separator {
                        divider: true,
                        spacing: 2
                    }
                ));
                assert!(matches!(components[2], MessageComponent::MediaGallery { .. }));
                assert!(matches!(components[3], MessageComponent::File { .. }));
                assert!(matches!(components[4], MessageComponent::ActionRow { .. }));
            }
            other => panic!("expected Container, got {other:?}"),
        }
    }
}
