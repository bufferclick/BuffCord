//! Pure-Rust Discord v9/v10 data models, Snowflake utilities, and instant-open disk cache.
#![allow(dead_code)]

pub mod api;
pub mod gateway;
pub mod images;
pub mod remote_auth;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PresenceStatus {
    Online,
    Idle,
    Dnd,
    #[default]
    Offline,
}

impl PresenceStatus {
    pub fn from_str_status(s: &str) -> Self {
        match s {
            "online" => Self::Online,
            "idle" => Self::Idle,
            "dnd" => Self::Dnd,
            _ => Self::Offline,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Idle => "Idle",
            Self::Dnd => "Do Not Disturb",
            Self::Offline => "Offline",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscordUser {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub global_name: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub bot: bool,
    #[serde(default)]
    pub accent_color: Option<u32>,
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub public_flags: u64,
}

impl DiscordUser {
    pub fn display_name(&self) -> &str {
        self.global_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.username)
    }

    pub fn initial(&self) -> String {
        self.display_name()
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string()
    }

    pub fn avatar_url(&self, size: u32) -> Option<String> {
        let hash = self.avatar.as_deref()?;
        if hash.is_empty() {
            return None;
        }
        Some(format!(
            "https://cdn.discordapp.com/avatars/{}/{hash}.png?size={size}",
            self.id
        ))
    }

    pub fn banner_url(&self) -> Option<String> {
        let hash = self.banner.as_deref()?;
        if hash.is_empty() {
            return None;
        }
        Some(format!(
            "https://cdn.discordapp.com/banners/{}/{hash}.png?size=480",
            self.id
        ))
    }

    pub fn badges(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        let f = self.public_flags;
        if f & (1 << 0) != 0 {
            out.push("Discord Staff");
        }
        if f & (1 << 1) != 0 {
            out.push("Partner");
        }
        if f & (1 << 2) != 0 {
            out.push("HypeSquad Events");
        }
        if f & (1 << 3) != 0 {
            out.push("Bug Hunter");
        }
        if f & (1 << 6) != 0 {
            out.push("HypeSquad Bravery");
        }
        if f & (1 << 7) != 0 {
            out.push("HypeSquad Brilliance");
        }
        if f & (1 << 8) != 0 {
            out.push("HypeSquad Balance");
        }
        if f & (1 << 9) != 0 {
            out.push("Early Supporter");
        }
        if f & (1 << 17) != 0 {
            out.push("Verified Bot Dev");
        }
        if f & (1 << 18) != 0 {
            out.push("Moderator Alumni");
        }
        if f & (1 << 22) != 0 {
            out.push("Active Developer");
        }
        out
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscordRole {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: u32,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub hoist: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscordChannel {
    pub id: String,
    #[serde(default)]
    pub guild_id: Option<String>,
    /// 0=Text, 1=DM, 2=Voice, 3=GroupDM, 4=Category, 5=Announcement, 10/11/12=Thread, 13=Stage, 15=Forum
    #[serde(default)]
    pub kind: u8,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub last_message_id: Option<String>,
    #[serde(default)]
    pub recipients: Vec<DiscordUser>,
}

impl DiscordChannel {
    pub fn is_text_like(&self) -> bool {
        matches!(self.kind, 0 | 1 | 3 | 5 | 10 | 11 | 12 | 15)
    }

    pub fn is_voice_like(&self) -> bool {
        matches!(self.kind, 2 | 13)
    }

    pub fn is_category(&self) -> bool {
        self.kind == 4
    }

    pub fn display_name(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        if !self.recipients.is_empty() {
            return self
                .recipients
                .iter()
                .map(DiscordUser::display_name)
                .collect::<Vec<_>>()
                .join(", ");
        }
        format!("channel-{}", safe_prefix(&self.id, 6))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscordGuild {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub channels: Vec<DiscordChannel>,
    #[serde(default)]
    pub roles: HashMap<String, DiscordRole>,
    #[serde(default)]
    pub member_count: u64,
    /// Map<channel_id, Vec<user_id>> for users currently in voice channels
    #[serde(skip)]
    pub voice_members: HashMap<String, Vec<String>>,
    /// Map<user_id, Vec<role_id>> learned from READY / messages / member list
    #[serde(skip)]
    pub member_roles: HashMap<String, Vec<String>>,
    /// Map<user_id, nickname>
    #[serde(skip)]
    pub member_nicks: HashMap<String, String>,
}

impl DiscordGuild {
    pub fn icon_url(&self) -> Option<String> {
        let hash = self.icon.as_deref()?;
        if hash.is_empty() {
            return None;
        }
        Some(format!(
            "https://cdn.discordapp.com/icons/{}/{hash}.png?size=64",
            self.id
        ))
    }

    pub fn initials(&self) -> String {
        let words: Vec<char> = self
            .name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(3)
            .collect();
        if words.is_empty() {
            "?".to_string()
        } else {
            words.into_iter().collect()
        }
    }

    pub fn member_color(&self, user_id: &str) -> Option<u32> {
        let role_ids = self.member_roles.get(user_id)?;
        role_ids
            .iter()
            .filter_map(|rid| self.roles.get(rid))
            .filter(|r| r.color != 0)
            .max_by_key(|r| r.position)
            .map(|r| r.color)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscordAttachment {
    pub id: String,
    pub filename: String,
    pub url: String,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

impl DiscordAttachment {
    pub fn is_image(&self) -> bool {
        if let Some(ct) = &self.content_type {
            if ct.starts_with("image/") {
                return true;
            }
        }
        let lower = self.filename.to_ascii_lowercase();
        lower.ends_with(".png")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".webp")
            || lower.ends_with(".gif")
            || lower.ends_with(".avif")
    }

    pub fn is_video(&self) -> bool {
        self.content_type
            .as_deref()
            .is_some_and(|mime| mime.starts_with("video/"))
            || [".mp4", ".webm", ".mov", ".m4v"]
                .iter()
                .any(|ext| self.filename.to_ascii_lowercase().ends_with(ext))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscordEmbedField {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub inline: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscordEmbed {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
    #[serde(default)]
    pub author_name: Option<String>,
    #[serde(default)]
    pub author_url: Option<String>,
    #[serde(default)]
    pub author_icon_url: Option<String>,
    #[serde(default)]
    pub provider_name: Option<String>,
    #[serde(default)]
    pub footer_text: Option<String>,
    #[serde(default)]
    pub footer_icon_url: Option<String>,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub fields: Vec<DiscordEmbedField>,
}

/// Unfurled media item used by Discord Components V2 (Thumbnail, MediaGallery, File).
#[allow(dead_code)]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UnfurledMediaItem {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

impl UnfurledMediaItem {
    pub fn best_url(&self) -> &str {
        self.proxy_url
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.url)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MediaGalleryItem {
    pub media: UnfurledMediaItem,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub spoiler: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SelectOption {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub default: bool,
}

/// Discord Message Components V1 & V2 (`flags & (1 << 15)` = `IS_COMPONENTS_V2`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum MessageComponent {
    /// Type 1: Action Row (up to 5 buttons or 1 select menu)
    ActionRow {
        #[serde(default)]
        components: Vec<MessageComponent>,
    },
    /// Type 2: Interactive or Link Button
    Button {
        /// 1=Primary(Blurple), 2=Secondary(Gray), 3=Success(Green), 4=Danger(Red), 5=Link, 6=Premium
        style: u8,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        emoji_name: Option<String>,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        disabled: bool,
    },
    /// Type 3/5/6/7/8: Select Menu
    SelectMenu {
        #[serde(default)]
        placeholder: Option<String>,
        #[serde(default)]
        options: Vec<SelectOption>,
        #[serde(default)]
        disabled: bool,
    },
    /// Type 9: Section (1-3 text children paired with a right-side Thumbnail or Button accessory)
    Section {
        #[serde(default)]
        components: Vec<MessageComponent>,
        #[serde(default)]
        accessory: Option<Box<MessageComponent>>,
    },
    /// Type 10: Text Display (full Discord Markdown block)
    TextDisplay { content: String },
    /// Type 11: Thumbnail accessory
    Thumbnail {
        media: UnfurledMediaItem,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        spoiler: bool,
    },
    /// Type 12: Media Gallery (1-10 images/videos in a grid)
    MediaGallery {
        #[serde(default)]
        items: Vec<MediaGalleryItem>,
    },
    /// Type 13: File component
    File {
        file: UnfurledMediaItem,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        size: Option<u64>,
        #[serde(default)]
        spoiler: bool,
    },
    /// Type 14: Separator (`spacing`: 1=small, 2=large)
    Separator { divider: bool, spacing: u8 },
    /// Type 17: Container (encapsulates child V2 components with optional left accent stripe)
    Container {
        #[serde(default)]
        components: Vec<MessageComponent>,
        #[serde(default)]
        accent_color: Option<u32>,
        #[serde(default)]
        spoiler: bool,
    },
}

/// Ordered Discord server folder (or single unfoldered server entry when `id.is_none()`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GuildFolder {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
    #[serde(default)]
    pub guild_ids: Vec<String>,
}

impl GuildFolder {
    /// True when this entry represents a real collapsible folder (not a standalone server slot).
    pub fn is_folder(&self) -> bool {
        self.id.is_some() || self.guild_ids.len() > 1
    }

    pub fn folder_key(&self, idx: usize) -> String {
        if let Some(id) = self.id {
            format!("folder_{id}")
        } else {
            format!("folder_idx_{idx}")
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscordReaction {
    pub emoji_name: String,
    #[serde(default)]
    pub emoji_id: Option<String>,
    pub count: u32,
    pub me: bool,
}

impl DiscordReaction {
    pub fn api_key(&self) -> String {
        match &self.emoji_id {
            Some(id) if !id.is_empty() => format!("{}:{id}", self.emoji_name),
            _ => self.emoji_name.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MessageReplyPreview {
    pub id: String,
    pub author_name: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscordMessage {
    pub id: String,
    pub channel_id: String,
    #[serde(default)]
    pub guild_id: Option<String>,
    pub author: DiscordUser,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub edited_timestamp: Option<String>,
    #[serde(default)]
    pub attachments: Vec<DiscordAttachment>,
    #[serde(default)]
    pub embeds: Vec<DiscordEmbed>,
    #[serde(default)]
    pub components: Vec<MessageComponent>,
    #[allow(dead_code)]
    #[serde(default)]
    pub flags: u64,
    #[serde(default)]
    pub reactions: Vec<DiscordReaction>,
    #[serde(default)]
    pub reply_to: Option<MessageReplyPreview>,
    #[serde(default)]
    pub mentions_me: bool,
    /// Used by Vencord-inspired MessageLogger plugin
    #[serde(default)]
    pub deleted_locally: bool,
    #[serde(default)]
    pub previous_contents: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DiscordProfile {
    pub user: DiscordUser,
    pub bio: String,
    pub pronouns: String,
    pub banner: Option<String>,
    pub accent_color: Option<u32>,
    pub premium_since: Option<String>,
    pub guild_nick: Option<String>,
    pub guild_joined_at: Option<String>,
    pub guild_roles: Vec<DiscordRole>,
    pub mutual_guilds: Vec<(String, String)>,
    pub mutual_friends_count: u32,
    pub loading: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DiscordQuest {
    pub id: String,
    pub title: String,
    pub game_title: String,
    pub reward_name: String,
    pub enrolled: bool,
    pub completed: bool,
    pub progress_pct: f32,
}

#[derive(Debug, Clone)]
pub struct Relationship {
    pub id: String,
    /// 1 = Friend, 2 = Blocked, 3 = Incoming request, 4 = Outgoing request
    pub kind: u8,
    pub user: DiscordUser,
}

#[derive(Debug, Clone)]
pub enum MemberListRow {
    Group { label: String, count: usize },
    Member { user_id: String, nick: Option<String>, role_color: Option<u32> },
}

#[derive(Debug, Clone, Default)]
pub struct UserPresence {
    pub status: PresenceStatus,
    pub custom_status: Option<String>,
    pub activity_name: Option<String>,
}

/// Compact disk cache for <50ms instant cold startup.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiskStateCache {
    pub self_user: Option<DiscordUser>,
    pub guilds: Vec<DiscordGuild>,
    #[serde(default)]
    pub guild_folders: Vec<GuildFolder>,
    pub dm_channels: Vec<DiscordChannel>,
    pub last_guild_id: Option<String>,
    pub last_channel_id: Option<String>,
    pub recent_messages: HashMap<String, Vec<DiscordMessage>>,
}

impl DiskStateCache {
    fn cache_path(data_dir: &Path, profile_id: &str) -> std::path::PathBuf {
        data_dir.join("cache").join(format!("{profile_id}.json"))
    }

    pub fn load(data_dir: &Path, profile_id: &str) -> Option<Self> {
        let path = Self::cache_path(data_dir, profile_id);
        let raw = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save(&self, data_dir: &Path, profile_id: &str) {
        let path = Self::cache_path(data_dir, profile_id);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // Cap cached messages per channel to keep startup deserialization <10ms
        let mut trimmed = self.clone();
        for msgs in trimmed.recent_messages.values_mut() {
            if msgs.len() > 35 {
                let keep_from = msgs.len() - 35;
                *msgs = msgs.split_off(keep_from);
            }
        }
        if let Ok(json) = serde_json::to_string(&trimmed) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// UTF-8-safe prefix helper (never panics on multi-byte characters).
pub fn safe_prefix(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// Decodes Discord's base64 `PreloadedUserSettings` protobuf (`user_settings_proto` from Gateway
/// `READY` or `GET /users/@me/settings-proto/1`) to extract exact custom server folders & order.
///
/// Schema (`discord-userdoccers/discord-protos`):
/// - `PreloadedUserSettings.guild_folders` = field 14 (length-delimited `GuildFolders`)
/// - `GuildFolders.folders` = field 1 (repeated length-delimited `GuildFolder`)
/// - `GuildFolders.guild_positions` = field 2 (repeated `fixed64`)
/// - `GuildFolder`:
///   - field 1: `repeated fixed64 guild_ids` (wire type 1 or packed wire type 2)
///   - field 2: `google.protobuf.Int64Value id` (length-delimited, inner field 1 varint)
///   - field 3: `google.protobuf.StringValue name` (length-delimited, inner field 1 string)
///   - field 4: `google.protobuf.UInt64Value color` (length-delimited, inner field 1 varint)
pub fn parse_user_settings_proto_guild_folders(b64: &str) -> Vec<GuildFolder> {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    let Ok(bytes) = BASE64.decode(b64.trim()) else {
        return Vec::new();
    };
    parse_preloaded_settings_bytes(&bytes)
}

fn read_pb_varint(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while *pos < data.len() && shift < 64 {
        let b = data[*pos];
        *pos += 1;
        result |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            return Some(result);
        }
        shift += 7;
    }
    None
}

fn skip_pb_field(data: &[u8], pos: &mut usize, wire_type: u64) -> Option<()> {
    match wire_type {
        0 => {
            read_pb_varint(data, pos)?;
            Some(())
        }
        1 => {
            if *pos + 8 > data.len() {
                return None;
            }
            *pos += 8;
            Some(())
        }
        2 => {
            let len = read_pb_varint(data, pos)? as usize;
            if *pos + len > data.len() {
                return None;
            }
            *pos += len;
            Some(())
        }
        5 => {
            if *pos + 4 > data.len() {
                return None;
            }
            *pos += 4;
            Some(())
        }
        _ => None,
    }
}

fn read_pb_len_slice<'a>(data: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let len = read_pb_varint(data, pos)? as usize;
    if *pos + len > data.len() {
        return None;
    }
    let slice = &data[*pos..*pos + len];
    *pos += len;
    Some(slice)
}

fn parse_pb_int_wrapper(slice: &[u8]) -> Option<u64> {
    let mut p = 0;
    while p < slice.len() {
        let tag = read_pb_varint(slice, &mut p)?;
        let field = tag >> 3;
        let wt = tag & 7;
        if field == 1 && wt == 0 {
            return read_pb_varint(slice, &mut p);
        }
        skip_pb_field(slice, &mut p, wt)?;
    }
    None
}

fn parse_pb_string_wrapper(slice: &[u8]) -> Option<String> {
    let mut p = 0;
    while p < slice.len() {
        let tag = read_pb_varint(slice, &mut p)?;
        let field = tag >> 3;
        let wt = tag & 7;
        if field == 1 && wt == 2 {
            let s = read_pb_len_slice(slice, &mut p)?;
            return String::from_utf8(s.to_vec()).ok();
        }
        skip_pb_field(slice, &mut p, wt)?;
    }
    None
}

fn parse_pb_guild_folder(slice: &[u8]) -> GuildFolder {
    let mut folder = GuildFolder::default();
    let mut p = 0;
    while p < slice.len() {
        let Some(tag) = read_pb_varint(slice, &mut p) else {
            break;
        };
        let field = tag >> 3;
        let wt = tag & 7;
        match (field, wt) {
            (1, 1) => {
                if p + 8 <= slice.len() {
                    let id = u64::from_le_bytes(slice[p..p + 8].try_into().unwrap_or([0; 8]));
                    p += 8;
                    if id != 0 {
                        folder.guild_ids.push(id.to_string());
                    }
                } else {
                    break;
                }
            }
            (1, 2) => {
                if let Some(packed) = read_pb_len_slice(slice, &mut p) {
                    for &chunk in packed.as_chunks::<8>().0 {
                        let id = u64::from_le_bytes(chunk);
                        if id != 0 {
                            folder.guild_ids.push(id.to_string());
                        }
                    }
                } else {
                    break;
                }
            }
            (2, 2) => {
                if let Some(sub) = read_pb_len_slice(slice, &mut p) {
                    if let Some(v) = parse_pb_int_wrapper(sub) {
                        folder.id = Some(v as i64);
                    }
                } else {
                    break;
                }
            }
            (3, 2) => {
                if let Some(sub) = read_pb_len_slice(slice, &mut p) {
                    if let Some(name) = parse_pb_string_wrapper(sub) {
                        if !name.is_empty() {
                            folder.name = Some(name);
                        }
                    }
                } else {
                    break;
                }
            }
            (4, 2) => {
                if let Some(sub) = read_pb_len_slice(slice, &mut p) {
                    if let Some(c) = parse_pb_int_wrapper(sub) {
                        folder.color = Some(c as u32);
                    }
                } else {
                    break;
                }
            }
            _ => {
                if skip_pb_field(slice, &mut p, wt).is_none() {
                    break;
                }
            }
        }
    }
    folder
}

fn parse_pb_guild_folders_msg(slice: &[u8]) -> Vec<GuildFolder> {
    let mut folders = Vec::new();
    let mut positions: Vec<String> = Vec::new();
    let mut p = 0;
    while p < slice.len() {
        let Some(tag) = read_pb_varint(slice, &mut p) else {
            break;
        };
        let field = tag >> 3;
        let wt = tag & 7;
        match (field, wt) {
            (1, 2) => {
                if let Some(sub) = read_pb_len_slice(slice, &mut p) {
                    let f = parse_pb_guild_folder(sub);
                    if !f.guild_ids.is_empty() {
                        folders.push(f);
                    }
                } else {
                    break;
                }
            }
            (2, 1) => {
                if p + 8 <= slice.len() {
                    let id = u64::from_le_bytes(slice[p..p + 8].try_into().unwrap_or([0; 8]));
                    p += 8;
                    if id != 0 {
                        positions.push(id.to_string());
                    }
                } else {
                    break;
                }
            }
            (2, 2) => {
                if let Some(packed) = read_pb_len_slice(slice, &mut p) {
                    for &chunk in packed.as_chunks::<8>().0 {
                        let id = u64::from_le_bytes(chunk);
                        if id != 0 {
                            positions.push(id.to_string());
                        }
                    }
                } else {
                    break;
                }
            }
            _ => {
                if skip_pb_field(slice, &mut p, wt).is_none() {
                    break;
                }
            }
        }
    }
    if folders.is_empty() && !positions.is_empty() {
        for gid in positions {
            folders.push(GuildFolder {
                id: None,
                name: None,
                color: None,
                guild_ids: vec![gid],
            });
        }
    }
    folders
}

fn parse_preloaded_settings_bytes(data: &[u8]) -> Vec<GuildFolder> {
    let mut p = 0;
    while p < data.len() {
        let Some(tag) = read_pb_varint(data, &mut p) else {
            break;
        };
        let field = tag >> 3;
        let wt = tag & 7;
        if field == 14 && wt == 2 {
            if let Some(sub) = read_pb_len_slice(data, &mut p) {
                return parse_pb_guild_folders_msg(sub);
            }
            break;
        }
        if skip_pb_field(data, &mut p, wt).is_none() {
            break;
        }
    }
    Vec::new()
}

/// Decodes a Discord Snowflake ID into a readable creation date (e.g. "May 14, 2021").
pub fn snowflake_to_date_string(id: &str) -> String {
    let Ok(sf) = id.parse::<u64>() else {
        return "Unknown".to_string();
    };
    let unix_secs = ((sf >> 22) + DISCORD_EPOCH_MS) / 1000;
    format_unix_date(unix_secs)
}

/// Formats an ISO-8601 Discord timestamp (`2026-11-28T18:58:12.123000+00:00`) cleanly.
pub fn format_message_timestamp(iso: &str) -> String {
    if iso.is_ascii() && iso.len() >= 16 {
        let date = &iso[0..10];
        let time = &iso[11..16];
        format!("{date} {time}")
    } else {
        iso.to_string()
    }
}

/// Converts a UNIX timestamp in seconds into `"Mon DD, YYYY"` without external chrono bloat.
pub fn format_unix_date(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    // Howard Hinnant's civil_from_days algorithm (exact Gregorian calendar)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mon = MONTHS.get((m as usize).saturating_sub(1)).copied().unwrap_or("Jan");
    format!("{mon} {d}, {year}")
}

/// Unread & mention tracker per channel.
#[derive(Debug, Default, Clone)]
pub struct ReadStateTracker {
    pub last_read_id: HashMap<String, String>,
    pub mention_counts: HashMap<String, u32>,
    pub unread_channels: HashSet<String>,
}

impl ReadStateTracker {
    pub fn is_unread(&self, channel_id: &str) -> bool {
        self.unread_channels.contains(channel_id)
    }

    pub fn mentions(&self, channel_id: &str) -> u32 {
        self.mention_counts.get(channel_id).copied().unwrap_or(0)
    }

    pub fn mark_read(&mut self, channel_id: &str, latest_msg_id: Option<&str>) {
        self.unread_channels.remove(channel_id);
        self.mention_counts.remove(channel_id);
        if let Some(id) = latest_msg_id {
            self.last_read_id.insert(channel_id.to_string(), id.to_string());
        }
    }

    pub fn note_incoming(&mut self, channel_id: &str, msg_id: &str, is_active: bool, is_mention: bool) {
        if is_active {
            self.mark_read(channel_id, Some(msg_id));
            return;
        }
        self.unread_channels.insert(channel_id.to_string());
        if is_mention {
            *self.mention_counts.entry(channel_id.to_string()).or_insert(0) += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_discord_snowflake_date() {
        // Discord's first epoch snowflake (2015-01-01)
        assert_eq!(snowflake_to_date_string("0"), "Jan 1, 2015");
        // Known 2016 snowflake
        assert_eq!(snowflake_to_date_string("175928847299117063"), "Apr 30, 2016");
    }

    #[test]
    fn decodes_preloaded_user_settings_guild_folders_proto() {
        // Build a synthetic PreloadedUserSettings protobuf containing field 14 (GuildFolders)
        // with one named colored folder containing 2 guild IDs and one standalone guild entry.
        fn push_varint(buf: &mut Vec<u8>, mut v: u64) {
            loop {
                let mut byte = (v & 0x7F) as u8;
                v >>= 7;
                if v != 0 {
                    byte |= 0x80;
                }
                buf.push(byte);
                if v == 0 {
                    break;
                }
            }
        }
        fn push_len(buf: &mut Vec<u8>, field: u64, payload: &[u8]) {
            push_varint(buf, (field << 3) | 2);
            push_varint(buf, payload.len() as u64);
            buf.extend_from_slice(payload);
        }

        // Folder 1: guild_ids = [111, 222] (packed fixed64), id = 42, name = "Gaming", color = 0x5865F2
        let mut f1 = Vec::new();
        let mut packed_ids = Vec::new();
        packed_ids.extend_from_slice(&111u64.to_le_bytes());
        packed_ids.extend_from_slice(&222u64.to_le_bytes());
        push_len(&mut f1, 1, &packed_ids);
        let mut id_wrap = Vec::new();
        push_varint(&mut id_wrap, 1 << 3);
        push_varint(&mut id_wrap, 42);
        push_len(&mut f1, 2, &id_wrap);
        let mut name_wrap = Vec::new();
        push_len(&mut name_wrap, 1, b"Gaming");
        push_len(&mut f1, 3, &name_wrap);
        let mut color_wrap = Vec::new();
        push_varint(&mut color_wrap, 1 << 3);
        push_varint(&mut color_wrap, 0x5865F2);
        push_len(&mut f1, 4, &color_wrap);

        // Folder 2: standalone server 333 (unpacked fixed64)
        let mut f2 = Vec::new();
        push_varint(&mut f2, (1 << 3) | 1);
        f2.extend_from_slice(&333u64.to_le_bytes());

        let mut gf = Vec::new();
        push_len(&mut gf, 1, &f1);
        push_len(&mut gf, 1, &f2);

        let mut root = Vec::new();
        push_len(&mut root, 14, &gf);

        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        let b64 = BASE64.encode(&root);
        let parsed = parse_user_settings_proto_guild_folders(&b64);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, Some(42));
        assert_eq!(parsed[0].name.as_deref(), Some("Gaming"));
        assert_eq!(parsed[0].color, Some(0x5865F2));
        assert_eq!(parsed[0].guild_ids, vec!["111", "222"]);
        assert!(parsed[0].is_folder());
        assert_eq!(parsed[1].id, None);
        assert_eq!(parsed[1].guild_ids, vec!["333"]);
        assert!(!parsed[1].is_folder());
    }
}
