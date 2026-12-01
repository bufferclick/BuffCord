//! Pure-Rust Modern Discord Visual Refresh UI for BuffCord (`BC.exe`).
//!
//! Architecture & Design:
//! - 100% native Rust (`egui 0.31`) rendered onto Win32 GDI (~17-22 MB RAM, zero GPU bloat).
//! - Modern Discord Visual Refresh Dark (Ash / Onyx) aesthetic: deep obsidian guild rail,
//!   crisp dark slate sidebars, subtle 1px hairlines (zero harsh separators), pinned bottom
//!   floating user dock, full-window Discord-style Settings view, grouped chat feed with
//!   hover-only action toolbar, dimmed-backdrop native Profile Cards, and two-column QR login.
//! - Native Unicode emoji fallback for chat; crisp geometric vector icons throughout BuffCord chrome.

pub mod markdown;
pub mod widgets;

use crate::accounts::AccountStore;
use crate::config::BuffCordConfig;
use crate::css::{BuffCordTheme, PRESET_MIDNIGHT_CSS, PRESET_OLED_BLACK_CSS};
use crate::discord::images::{DecodedImage, ImageCache, ImageKind};
use crate::discord::remote_auth::QrMatrix;
use crate::discord::{
    format_message_timestamp, snowflake_to_date_string, DiscordAttachment, DiscordChannel,
    DiscordEmbed, DiscordGuild, DiscordMessage, DiscordProfile, DiscordQuest, DiscordRole,
    DiscordUser, GuildFolder, MemberListRow, MessageComponent, PresenceStatus, ReadStateTracker,
    Relationship, UserPresence,
};
use crate::memory::MemoryStats;
use crate::plugins::BUILTIN_PLUGINS;
use crate::ui::markdown::{render_markdown, MarkdownClick, MarkdownContext};
use crate::ui::widgets::{
    danger_button, discord_switch, fallback_avatar_color, hairline_h, icon_button, paint_avatar,
    paint_icon, pill_badge, primary_button, primary_button_wide, rgb_from_u32, secondary_button,
    status_color, styled_button_sized, success_button, VectorIcon,
};
use egui::{
    pos2, vec2, Align, Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Key,
    Layout, Margin, Order, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const CALL_INJECT_JS: &str = include_str!("call_inject.js");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainView {
    Chat,
    Friends,
    Quests,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Plugins,
    GameMode,
    Accounts,
    QuickCss,
    EditProfile,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginTab {
    QrCode,
    EmailPassword,
    Token,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendsFilter {
    Online,
    All,
    Pending,
    Blocked,
}

/// Actions emitted by the UI to be executed by `main.rs` (async REST, Gateway, Call window, OS).
#[derive(Debug, Clone)]
pub enum UiAction {
    // Auth & Accounts
    SubmitEmailLogin { email: String, password: String },
    SubmitMfaCode { ticket: String, code: String },
    SubmitTokenLogin(String),
    RefreshQrLogin,
    OpenCaptchaLoginWindow,
    SwitchAccount(String),
    RemoveAccount(String),
    StartAddAccount,
    FactoryReset,

    // Navigation & Fetching
    FetchGuildChannels(String),
    SelectChannel { guild_id: Option<String>, channel_id: String },
    PrefetchChannel(String),
    LoadOlderMessages { channel_id: String, before_id: String },
    SendMessage {
        channel_id: String,
        content: String,
        reply_to: Option<String>,
        ping_reply: bool,
        attachment: Option<PathBuf>,
    },
    EditMessage { channel_id: String, message_id: String, content: String },
    DeleteMessage { channel_id: String, message_id: String },
    ToggleReaction { channel_id: String, message_id: String, emoji_key: String, add: bool },
    TriggerTyping(String),
    PickAttachmentFile,

    // Profiles, DMs, Friends, Quests, Pins, Search
    OpenUserProfile { user_id: String, guild_id: Option<String> },
    OpenDmWithUser(String),
    AcceptFriend(String),
    RemoveRelationship(String),
    LoadPins(String),
    SearchMessages { guild_id: Option<String>, channel_id: String, query: String },
    LoadQuests,
    SaveOwnProfile { global_name: String, bio: String, pronouns: String },

    // Voice / Video / Screen Share (On-Demand Call Window)
    OpenCallWindow { guild_id: Option<String>, channel_id: String, label: String },
    CloseCallWindow,

    // Presence, Game Mode, Settings, OS
    SetPresence(PresenceStatus),
    SaveConfig,
    StripNow,
    TestPing,
    OpenUrl(String),
    CopyText(String),
}

pub struct BuffCordUiState {
    pub version: &'static str,
    pub show_login: bool,
    pub login_tab: LoginTab,
    pub login_email: String,
    pub login_password: String,
    pub login_mfa_ticket: Option<String>,
    pub login_mfa_code: String,
    pub login_token_input: String,
    pub login_status: Option<String>,
    pub login_error: Option<String>,
    pub login_busy: bool,
    pub login_needs_captcha: bool,
    pub qr_matrix: Option<QrMatrix>,
    pub qr_status: String,

    pub gateway_status: String,
    pub ram: MemoryStats,
    pub call_window_open: bool,
    pub call_label: String,
    pub call_started_at: Option<Instant>,

    // Discord data
    pub self_user: Option<DiscordUser>,
    pub self_status: PresenceStatus,
    pub guilds: Vec<DiscordGuild>,
    pub guild_folders: Vec<GuildFolder>,
    pub dm_channels: Vec<DiscordChannel>,
    pub relationships: Vec<Relationship>,
    pub users: HashMap<String, DiscordUser>,
    pub presences: HashMap<String, UserPresence>,
    pub messages: HashMap<String, Vec<DiscordMessage>>,
    pub loading_channels: HashSet<String>,
    pub channel_errors: HashMap<String, String>,
    pub member_lists: HashMap<String, Vec<MemberListRow>>,
    pub typing_users: HashMap<String, Vec<(String, String, Instant)>>,
    pub read_state: ReadStateTracker,

    // Active navigation
    pub selected_guild_id: Option<String>,
    pub selected_channel_id: Option<String>,
    pub last_channel_by_guild: HashMap<String, String>,
    pub expanded_folders: HashSet<String>,
    pub revealed_spoilers: HashSet<String>,
    pub last_prefetch_at: Option<Instant>,
    pub main_view: MainView,
    pub friends_filter: FriendsFilter,
    pub dm_filter: String,
    pub plugin_search: String,
    pub collapsed_categories: HashSet<String>,
    pub show_member_list: bool,
    pub scroll_to_bottom: bool,

    // Composer
    pub composer_text: String,
    pub replying_to: Option<(String, String)>,
    pub reply_ping: bool,
    pub editing_msg: Option<(String, String)>,
    pub pending_attachment: Option<PathBuf>,
    pub last_typing_sent: Option<Instant>,

    // Popouts & Panels
    pub active_profile: Option<DiscordProfile>,
    pub lightbox_image_url: Option<String>,
    pub hovered_message: Option<(String, String, String)>,
    pub show_account_menu: bool,
    pub show_status_menu: bool,
    pub show_settings: bool,
    pub settings_tab: SettingsTab,
    pub show_pins: bool,
    pub pins_messages: Vec<DiscordMessage>,
    pub pins_loading: bool,

    pub search_query: String,
    pub show_search_results: bool,
    pub search_results: Vec<DiscordMessage>,
    pub search_loading: bool,

    pub quests: Vec<DiscordQuest>,
    pub quests_loading: bool,
    pub quests_error: Option<String>,

    // Edit Profile fields
    pub edit_display_name: String,
    pub edit_pronouns: String,
    pub edit_bio: String,
    pub edit_profile_status: Option<String>,

    // CSS draft & compiled live theme
    pub quick_css_draft: String,
    pub theme: BuffCordTheme,

    // Toast / status banner inside UI
    pub banner_notice: Option<(String, Instant)>,
}

impl BuffCordUiState {
    pub fn new(version: &'static str, config: &BuffCordConfig, has_account: bool) -> Self {
        let theme = if config.is_plugin_enabled("quick_css") {
            BuffCordTheme::from_quick_css(&config.quick_css)
        } else {
            BuffCordTheme::default()
        };
        Self {
            version,
            show_login: !has_account,
            login_tab: LoginTab::EmailPassword,
            login_email: String::new(),
            login_password: String::new(),
            login_mfa_ticket: None,
            login_mfa_code: String::new(),
            login_token_input: String::new(),
            login_status: None,
            login_error: None,
            login_busy: false,
            login_needs_captcha: false,
            qr_matrix: None,
            qr_status: "Generating Discord QR code...".to_string(),

            gateway_status: "Connecting...".to_string(),
            ram: MemoryStats::default(),
            call_window_open: false,
            call_label: String::new(),
            call_started_at: None,

            self_user: None,
            self_status: PresenceStatus::Online,
            guilds: Vec::new(),
            guild_folders: Vec::new(),
            dm_channels: Vec::new(),
            relationships: Vec::new(),
            users: HashMap::new(),
            presences: HashMap::new(),
            messages: HashMap::new(),
            loading_channels: HashSet::new(),
            channel_errors: HashMap::new(),
            member_lists: HashMap::new(),
            typing_users: HashMap::new(),
            read_state: ReadStateTracker::default(),

            selected_guild_id: None,
            selected_channel_id: None,
            last_channel_by_guild: HashMap::new(),
            expanded_folders: HashSet::new(),
            revealed_spoilers: HashSet::new(),
            last_prefetch_at: None,
            main_view: MainView::Chat,
            friends_filter: FriendsFilter::Online,
            dm_filter: String::new(),
            plugin_search: String::new(),
            collapsed_categories: HashSet::new(),
            show_member_list: true,
            scroll_to_bottom: true,

            composer_text: String::new(),
            replying_to: None,
            reply_ping: !config.is_plugin_enabled("no_reply_mention"),
            editing_msg: None,
            pending_attachment: None,
            last_typing_sent: None,

            active_profile: None,
            lightbox_image_url: None,
            hovered_message: None,
            show_account_menu: false,
            show_status_menu: false,
            show_settings: false,
            settings_tab: SettingsTab::Plugins,
            show_pins: false,
            pins_messages: Vec::new(),
            pins_loading: false,

            search_query: String::new(),
            show_search_results: false,
            search_results: Vec::new(),
            search_loading: false,

            quests: Vec::new(),
            quests_loading: false,
            quests_error: None,

            edit_display_name: String::new(),
            edit_pronouns: String::new(),
            edit_bio: String::new(),
            edit_profile_status: None,

            quick_css_draft: config.quick_css.clone(),
            theme,
            banner_notice: None,
        }
    }

    pub fn recompute_theme(&mut self, config: &BuffCordConfig) {
        self.theme = if config.is_plugin_enabled("quick_css") {
            BuffCordTheme::from_quick_css(&config.quick_css)
        } else {
            BuffCordTheme::default()
        };
    }

    pub fn notify_banner(&mut self, msg: impl Into<String>) {
        self.banner_notice = Some((msg.into(), Instant::now()));
    }

    pub fn current_guild(&self) -> Option<&DiscordGuild> {
        let gid = self.selected_guild_id.as_deref()?;
        self.guilds.iter().find(|g| g.id == gid)
    }

    pub fn current_channel(&self) -> Option<&DiscordChannel> {
        let cid = self.selected_channel_id.as_deref()?;
        if let Some(g) = self.current_guild() {
            if let Some(ch) = g.channels.iter().find(|c| c.id == cid) {
                return Some(ch);
            }
        }
        self.dm_channels.iter().find(|c| c.id == cid)
    }

    pub fn blocked_user_ids(&self) -> HashSet<&str> {
        self.relationships
            .iter()
            .filter(|r| r.kind == 2)
            .map(|r| r.user.id.as_str())
            .collect()
    }
}

/// Checks whether the user is currently holding `Ctrl + Shift + Alt` (Factory Reset chord).
fn is_factory_reset_chord_held(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.modifiers.ctrl && i.modifiers.shift && i.modifiers.alt)
        || crate::memory::ctrl_shift_alt_held()
}

fn visible_image_texture<F>(
    ui: &Ui,
    images: &mut ImageCache,
    url: &str,
    kind: ImageKind,
    expected_rect: Rect,
    rt: &tokio::runtime::Handle,
    on_image: &F,
) -> Option<egui::TextureHandle>
where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    if ui.is_rect_visible(expected_rect) {
        images.get_or_request(url, kind, rt, on_image.clone()).cloned()
    } else {
        images.get_cached(url, kind).cloned()
    }
}

/// Renders one complete frame of BuffCord and returns any emitted `UiAction`s.
pub fn render_app<F>(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    config: &mut BuffCordConfig,
    accounts: &AccountStore,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
) -> Vec<UiAction>
where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    state.theme.apply_to_egui(ctx);
    let mut actions = Vec::new();
    let factory_chord = is_factory_reset_chord_held(ctx);

    // Discord-style quick reply: press R while a message (or its hover toolbar) is under
    // the pointer. Don't steal R from an active text field or trigger in another view.
    if state.main_view == MainView::Chat
        && !ctx.wants_keyboard_input()
        && ctx.input(|i| i.key_pressed(Key::R))
    {
        if let (Some(channel_id), Some((hovered_channel, message_id, author_name))) =
            (state.selected_channel_id.as_ref(), state.hovered_message.clone())
        {
            if channel_id == &hovered_channel {
                state.replying_to = Some((message_id, author_name));
            }
        }
    }
    if state.main_view != MainView::Chat {
        state.hovered_message = None;
    }

    // Global Ctrl + Alt + Shift + F Factory Reset shortcut (works anywhere in BuffCord!)
    if factory_chord && ctx.input(|i| i.key_pressed(Key::F)) {
        actions.push(UiAction::FactoryReset);
        return actions;
    }

    // Expire old typing indicators & transient banners
    let now = Instant::now();
    for list in state.typing_users.values_mut() {
        list.retain(|(_, _, t)| now.duration_since(*t) < Duration::from_secs(8));
    }
    if let Some((_, ts)) = &state.banner_notice {
        if now.duration_since(*ts) > Duration::from_secs(5) {
            state.banner_notice = None;
        }
    }

    // ESC closes overlays cleanly (just like official Discord)
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        if state.lightbox_image_url.is_some() {
            state.lightbox_image_url = None;
        } else if state.active_profile.is_some() {
            state.active_profile = None;
        } else if state.show_account_menu || state.show_status_menu {
            state.show_account_menu = false;
            state.show_status_menu = false;
        } else if state.show_pins || state.show_search_results {
            state.show_pins = false;
            state.show_search_results = false;
        } else if state.show_settings {
            state.show_settings = false;
        } else if state.editing_msg.is_some() {
            state.editing_msg = None;
            state.composer_text.clear();
        } else if state.replying_to.is_some() {
            state.replying_to = None;
        }
    }

    // 1. Login / Add Account Screen
    if state.show_login {
        render_login_screen(ctx, state, accounts, &mut actions, factory_chord);
        return actions;
    }

    // 2. Full-Window Discord-Style Settings View
    if state.show_settings {
        render_settings_view(ctx, state, config, accounts, &mut actions, factory_chord);
        return actions;
    }

    // 3. Slim Top Bar (Discord Desktop Visual Refresh chrome)
    render_top_bar(ctx, state, &mut actions);

    // 4. Leftmost Guild Icon Rail (68px)
    render_guild_rail(ctx, state, images, rt, on_image, &mut actions, factory_chord);

    // 5. Channel / DM Sidebar (246px) with 100% pinned bottom floating User Dock
    render_channel_sidebar(ctx, state, config, images, rt, on_image, &mut actions);

    // 6. Right Member List (only in Guild Chat when toggled on)
    if state.main_view == MainView::Chat
        && state.selected_guild_id.is_some()
        && state.show_member_list
    {
        render_member_list(ctx, state, images, rt, on_image, &mut actions);
    }

    // 7. Main Center Panel (Chat, Friends, or Quests)
    render_center_panel(ctx, state, config, images, rt, on_image, &mut actions);

    // 8. Floating Popouts & Dimmed-Backdrop Profile Card
    if state.show_account_menu {
        render_account_switcher_popout(ctx, state, accounts, &mut actions, factory_chord);
    }
    if state.show_status_menu {
        render_status_popout(ctx, state, &mut actions);
    }
    if state.show_pins {
        render_pins_popout(ctx, state);
    }
    if state.show_search_results {
        render_search_popout(ctx, state);
    }
    if state.active_profile.is_some() {
        render_profile_card_overlay(ctx, state, images, rt, on_image, &mut actions);
    }
    if state.lightbox_image_url.is_some() {
        render_image_lightbox_overlay(ctx, state, images, rt, on_image, &mut actions);
    }

    actions
}

// ============================================================================
// 1. SLIM DISCORD DESKTOP TOP BAR
// ============================================================================

fn render_top_bar(ctx: &egui::Context, state: &mut BuffCordUiState, actions: &mut Vec<UiAction>) {
    let theme = state.theme.clone();
    egui::TopBottomPanel::top("bc_top_bar")
        .exact_height(32.0)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme.bg_tertiary)
                .inner_margin(Margin::symmetric(12, 4)),
        )
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                // Brand emblem + title
                let (ico_rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                ui.painter()
                    .rect_filled(ico_rect, CornerRadius::same(4), theme.accent);
                paint_icon(
                    ui.painter(),
                    ico_rect.shrink(3.0),
                    VectorIcon::Lightning,
                    Color32::WHITE,
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("BuffCord")
                        .strong()
                        .size(12.5)
                        .color(theme.text_header),
                );

                // Connection status chip
                let is_connected = state.gateway_status == "Connected";
                let is_err = state.gateway_status.contains("failed")
                    || state.gateway_status.contains("error")
                    || state.gateway_status.contains("closed");
                let dot_color = if is_connected {
                    theme.green
                } else if is_err {
                    theme.red
                } else {
                    theme.yellow
                };

                ui.add_space(6.0);
                Frame::new()
                    .fill(Color32::from_rgb(0x1B, 0x1C, 0x22))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let (dot_r, _) =
                                ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
                            ui.painter()
                                .circle_filled(dot_r.center(), 3.2, dot_color);
                            ui.label(
                                RichText::new(&state.gateway_status)
                                    .size(11.0)
                                    .color(if is_connected {
                                        theme.text_muted
                                    } else {
                                        theme.text_normal
                                    }),
                            );
                        });
                    });

                if let Some((notice, _)) = &state.banner_notice {
                    ui.add_space(6.0);
                    pill_badge(
                        ui,
                        notice,
                        Color32::from_rgb(0x28, 0x2C, 0x4C),
                        theme.mention_fg,
                    );
                }

                // Right-aligned telemetry + quick action icons
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;

                    if icon_button(
                        ui,
                        VectorIcon::Gear,
                        24.0,
                        state.show_settings,
                        "BuffCord Settings",
                        &theme,
                    )
                    .clicked()
                    {
                        state.show_settings = true;
                    }

                    if icon_button(
                        ui,
                        VectorIcon::Power,
                        24.0,
                        false,
                        "Strip to Game Mode (hide UI to tray & trim RAM)",
                        &theme,
                    )
                    .clicked()
                    {
                        actions.push(UiAction::StripNow);
                    }

                    // Live RAM telemetry chip
                    let ram_mb = state.ram.total_mb;
                    let (ram_bg, ram_fg) = if ram_mb < 55 {
                        (Color32::from_rgb(0x16, 0x2C, 0x20), Color32::from_rgb(0x57, 0xF2, 0x87))
                    } else if ram_mb < 120 {
                        (Color32::from_rgb(0x2D, 0x26, 0x16), theme.yellow)
                    } else {
                        (Color32::from_rgb(0x32, 0x19, 0x1B), theme.red)
                    };
                    let ram_label = if state.call_window_open {
                        format!("{ram_mb} MB (In Call)")
                    } else {
                        format!("{ram_mb} MB RAM")
                    };
                    pill_badge(ui, &ram_label, ram_bg, ram_fg);
                });
            });
        });
}

// ============================================================================
// 2. LEFTMOST GUILD ICON RAIL (68px)
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn render_guild_rail<F>(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
    factory_chord: bool,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    egui::SidePanel::left("bc_guild_rail")
        .exact_width(68.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme.bg_tertiary)
                .inner_margin(Margin::symmetric(0, 8)),
        )
        .show(ctx, |ui| {
            // Home / Direct Messages icon
            let is_home = state.selected_guild_id.is_none();
            let home_resp = paint_guild_pill(
                ui,
                is_home,
                false,
                0,
                None,
                None,
                true,
                "Direct Messages & Friends",
                &theme,
            );
            if home_resp.clicked() {
                state.selected_guild_id = None;
                state.main_view = if state.selected_channel_id.is_some()
                    && state
                        .dm_channels
                        .iter()
                        .any(|c| Some(c.id.as_str()) == state.selected_channel_id.as_deref())
                {
                    MainView::Chat
                } else {
                    MainView::Friends
                };
            }

            ui.add_space(6.0);
            // Crisp centered 32px divider bar
            let (div_r, _) = ui.allocate_exact_size(vec2(68.0, 2.0), Sense::hover());
            ui.painter().line_segment(
                [
                    pos2(div_r.center().x - 16.0, div_r.center().y),
                    pos2(div_r.center().x + 16.0, div_r.center().y),
                ],
                Stroke::new(1.5_f32, theme.border_subtle),
            );
            ui.add_space(6.0);

            // Scrollable server list (leaves space at bottom for + / Factory Reset button)
            let bottom_btn_h = 56.0;
            let scroll_h = (ui.available_height() - bottom_btn_h).max(60.0);

            ScrollArea::vertical()
                .id_salt("bc_guild_rail_scroll")
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;

                    struct GuildRailItem {
                        id: String,
                        name: String,
                        icon_url: Option<String>,
                        initials: String,
                        channel_ids: Vec<String>,
                    }

                    let guild_map: HashMap<String, GuildRailItem> = state
                        .guilds
                        .iter()
                        .map(|g| {
                            (
                                g.id.clone(),
                                GuildRailItem {
                                    id: g.id.clone(),
                                    name: g.name.clone(),
                                    icon_url: g.icon_url(),
                                    initials: g.initials(),
                                    channel_ids: g.channels.iter().map(|c| c.id.clone()).collect(),
                                },
                            )
                        })
                        .collect();

                    // Build ordered rail entries from user's exact Discord guild_folders,
                    // prepending any newly joined guilds not yet listed in guild_folders.
                    let mut seen: HashSet<String> = HashSet::new();
                    let mut ordered_folders: Vec<(String, GuildFolder)> = Vec::new();
                    for (idx, f) in state.guild_folders.iter().enumerate() {
                        let valid_ids: Vec<String> = f
                            .guild_ids
                            .iter()
                            .filter(|gid| guild_map.contains_key(*gid) && seen.insert((*gid).clone()))
                            .cloned()
                            .collect();
                        if !valid_ids.is_empty() {
                            ordered_folders.push((
                                f.folder_key(idx),
                                GuildFolder {
                                    id: f.id,
                                    name: f.name.clone(),
                                    color: f.color,
                                    guild_ids: valid_ids,
                                },
                            ));
                        }
                    }

                    let mut unlisted: Vec<(String, GuildFolder)> = Vec::new();
                    for g in &state.guilds {
                        if seen.insert(g.id.clone()) {
                            unlisted.push((
                                format!("single_{}", g.id),
                                GuildFolder {
                                    id: None,
                                    name: None,
                                    color: None,
                                    guild_ids: vec![g.id.clone()],
                                },
                            ));
                        }
                    }
                    unlisted.extend(ordered_folders);

                    let select_guild = |gid: String,
                                        state: &mut BuffCordUiState,
                                        actions: &mut Vec<UiAction>| {
                        state.selected_guild_id = Some(gid.clone());
                        state.main_view = MainView::Chat;
                        let target_ch = state
                            .guilds
                            .iter()
                            .find(|g| g.id == gid)
                            .and_then(|g| {
                                // 1. Prefer previously visited channel in this server
                                if let Some(prev) = state.last_channel_by_guild.get(&gid) {
                                    if g.channels.iter().any(|c| c.id == *prev && c.is_text_like()) {
                                        return Some(prev.clone());
                                    }
                                }
                                // 2. Prefer common public channels (general / chat / lobby)
                                g.channels
                                    .iter()
                                    .find(|c| {
                                        c.kind == 0
                                            && matches!(
                                                c.name.to_ascii_lowercase().as_str(),
                                                "general" | "chat" | "lobby" | "main"
                                            )
                                    })
                                    // 3. Otherwise first standard text channel (kind == 0)
                                    .or_else(|| g.channels.iter().find(|c| c.kind == 0))
                                    // 4. Fallback to any text-like channel
                                    .or_else(|| g.channels.iter().find(|c| c.is_text_like()))
                                    .map(|c| c.id.clone())
                            });

                        if let Some(cid) = target_ch {
                            state.selected_channel_id = Some(cid.clone());
                            state.last_channel_by_guild.insert(gid.clone(), cid.clone());
                            state.scroll_to_bottom = true;
                            actions.push(UiAction::SelectChannel {
                                guild_id: Some(gid),
                                channel_id: cid,
                            });
                        } else {
                            state.selected_channel_id = None;
                            actions.push(UiAction::FetchGuildChannels(gid));
                        }
                    };

                    for (folder_key, folder) in unlisted {
                        if !folder.is_folder() {
                            if let Some(gid) = folder.guild_ids.first() {
                                if let Some(item) = guild_map.get(gid) {
                                    let selected =
                                        state.selected_guild_id.as_deref() == Some(item.id.as_str());
                                    let mut unread = false;
                                    let mut mentions = 0u32;
                                    for cid in &item.channel_ids {
                                        if state.read_state.is_unread(cid) {
                                            unread = true;
                                        }
                                        mentions += state.read_state.mentions(cid);
                                    }
                                    let expected_icon = Rect::from_min_size(ui.cursor().min, vec2(68.0, 44.0));
                                    let tex = item.icon_url.as_deref().and_then(|url| {
                                        visible_image_texture(
                                            ui, images, url, ImageKind::ServerIcon, expected_icon, rt, on_image,
                                        )
                                    });
                                    let resp = paint_guild_pill(
                                        ui,
                                        selected,
                                        unread,
                                        mentions,
                                        tex.as_ref(),
                                        Some(item.initials.as_str()),
                                        false,
                                        &item.name,
                                        &theme,
                                    );
                                    if resp.clicked() {
                                        select_guild(item.id.clone(), state, actions);
                                    }
                                }
                            }
                            continue;
                        }

                        // Collapsible Server Folder!
                        let is_expanded = state.expanded_folders.contains(&folder_key);
                        let folder_accent = folder
                            .color
                            .filter(|&c| c != 0)
                            .map(rgb_from_u32)
                            .unwrap_or(theme.accent);
                        let folder_label = folder
                            .name
                            .clone()
                            .unwrap_or_else(|| format!("Folder ({})", folder.guild_ids.len()));

                        let mut folder_selected = false;
                        let mut folder_unread = false;
                        let mut folder_mentions = 0u32;
                        for gid in &folder.guild_ids {
                            if state.selected_guild_id.as_deref() == Some(gid.as_str()) {
                                folder_selected = true;
                            }
                            if let Some(item) = guild_map.get(gid) {
                                for cid in &item.channel_ids {
                                    if state.read_state.is_unread(cid) {
                                        folder_unread = true;
                                    }
                                    folder_mentions += state.read_state.mentions(cid);
                                }
                            }
                        }

                        if !is_expanded {
                            // Collapsed 2x2 mini-grid folder pill
                            let mut mini_items: Vec<(Option<egui::TextureHandle>, String)> =
                                Vec::new();
                            for gid in folder.guild_ids.iter().take(4) {
                                if let Some(item) = guild_map.get(gid) {
                                    let expected_icon = Rect::from_min_size(ui.cursor().min, vec2(44.0, 44.0));
                                    let tex = item.icon_url.as_deref().and_then(|url| {
                                        visible_image_texture(
                                            ui, images, url, ImageKind::ServerIcon, expected_icon, rt, on_image,
                                        )
                                    });
                                    mini_items.push((tex, item.initials.clone()));
                                }
                            }
                            let resp = paint_collapsed_folder_pill(
                                ui,
                                folder_selected,
                                folder_unread,
                                folder_mentions,
                                folder_accent,
                                &mini_items,
                                &folder_label,
                                &theme,
                            );
                            if resp.clicked() {
                                state.expanded_folders.insert(folder_key);
                            }
                        } else {
                            // Expanded folder container with collapse header + child server icons
                            let container_bg = Color32::from_rgba_unmultiplied(
                                folder_accent.r(),
                                folder_accent.g(),
                                folder_accent.b(),
                                28,
                            );
                            let container_stroke = Color32::from_rgba_unmultiplied(
                                folder_accent.r(),
                                folder_accent.g(),
                                folder_accent.b(),
                                72,
                            );
                            ui.horizontal(|ui| {
                                ui.add_space(6.0);
                                Frame::new()
                                    .fill(container_bg)
                                    .stroke(Stroke::new(1.0_f32, container_stroke))
                                    .corner_radius(CornerRadius::same(16))
                                    .inner_margin(Margin::symmetric(0, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(56.0);
                                        ui.vertical_centered(|ui| {
                                            ui.spacing_mut().item_spacing.y = 6.0;
                                            let (hdr_r, hdr_resp) = ui.allocate_exact_size(
                                                vec2(44.0, 34.0),
                                                Sense::click(),
                                            );
                                            let hdr_resp = hdr_resp
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .on_hover_text(format!(
                                                    "{folder_label} — click to collapse"
                                                ));
                                            let p = ui.painter();
                                            let hdr_bg = Color32::from_rgba_unmultiplied(
                                                folder_accent.r(),
                                                folder_accent.g(),
                                                folder_accent.b(),
                                                if hdr_resp.hovered() { 95 } else { 58 },
                                            );
                                            p.rect_filled(hdr_r, CornerRadius::same(12), hdr_bg);
                                            // Crisp minimal vector folder glyph
                                            let fr = hdr_r.shrink2(vec2(12.0, 9.0));
                                            let tab = Rect::from_min_size(
                                                fr.min,
                                                vec2(fr.width() * 0.45, 4.0),
                                            );
                                            p.rect_filled(tab, CornerRadius::same(2), folder_accent);
                                            let body = Rect::from_min_max(
                                                pos2(fr.min.x, fr.min.y + 3.0),
                                                fr.max,
                                            );
                                            p.rect_filled(
                                                body,
                                                CornerRadius::same(3),
                                                folder_accent,
                                            );
                                            if hdr_resp.clicked() {
                                                state.expanded_folders.remove(&folder_key);
                                            }

                                            for gid in &folder.guild_ids {
                                                if let Some(item) = guild_map.get(gid) {
                                                    let selected =
                                                        state.selected_guild_id.as_deref()
                                                            == Some(item.id.as_str());
                                                    let mut unread = false;
                                                    let mut mentions = 0u32;
                                                    for cid in &item.channel_ids {
                                                        if state.read_state.is_unread(cid) {
                                                            unread = true;
                                                        }
                                                        mentions += state.read_state.mentions(cid);
                                                    }
                                                    let expected_icon = Rect::from_min_size(
                                                        ui.cursor().min,
                                                        vec2(44.0, 44.0),
                                                    );
                                                    let tex = item.icon_url.as_deref().and_then(|url| {
                                                        visible_image_texture(
                                                            ui, images, url, ImageKind::ServerIcon,
                                                            expected_icon, rt, on_image,
                                                        )
                                                    });
                                                    let resp = paint_folder_child_guild(
                                                        ui,
                                                        selected,
                                                        unread,
                                                        mentions,
                                                        tex.as_ref(),
                                                        &item.initials,
                                                        &item.name,
                                                        &theme,
                                                    );
                                                    if resp.clicked() {
                                                        select_guild(
                                                            item.id.clone(),
                                                            state,
                                                            actions,
                                                        );
                                                    }
                                                }
                                            }
                                        });
                                    });
                            });
                        }
                    }
                });

            // Bottom pinned Add Account / Factory Reset circle button
            ui.add_space(6.0);
            let (row_r, _) = ui.allocate_exact_size(vec2(68.0, 44.0), Sense::hover());
            let btn_rect = Rect::from_center_size(row_r.center(), vec2(44.0, 44.0));
            let resp = ui
                .interact(btn_rect, Id::new("bc_rail_add_acc"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let hovered = resp.hovered();
            let (bg, fg, icon, tip) = if factory_chord {
                (
                    theme.red,
                    Color32::WHITE,
                    VectorIcon::Trash,
                    "FACTORY RESET BUFFCORD (Ctrl+Shift+Alt held) — wipe all local accounts, settings & cache",
                )
            } else if hovered {
                (
                    theme.green,
                    Color32::WHITE,
                    VectorIcon::Plus,
                    "Add Discord Account (hold Ctrl+Shift+Alt to Factory Reset BuffCord)",
                )
            } else {
                (
                    Color32::from_rgb(0x23, 0x24, 0x2B),
                    theme.green,
                    VectorIcon::Plus,
                    "Add Discord Account (hold Ctrl+Shift+Alt to Factory Reset BuffCord)",
                )
            };
            let radius = if hovered || factory_chord { 14 } else { 22 };
            ui.painter()
                .rect_filled(btn_rect, CornerRadius::same(radius), bg);
            paint_icon(ui.painter(), btn_rect.shrink(12.0), icon, fg);
            if resp.on_hover_text(tip).clicked() {
                if factory_chord {
                    actions.push(UiAction::FactoryReset);
                } else {
                    actions.push(UiAction::StartAddAccount);
                }
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn paint_guild_pill(
    ui: &mut Ui,
    selected: bool,
    unread: bool,
    mentions: u32,
    tex: Option<&egui::TextureHandle>,
    initials: Option<&str>,
    is_home: bool,
    tooltip: &str,
    theme: &BuffCordTheme,
) -> egui::Response {
    let (row_rect, resp) = ui.allocate_exact_size(vec2(68.0, 44.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let p = ui.painter();

    // Official Discord left pill indicator
    if selected || hovered || unread {
        let pill_h = if selected {
            34.0
        } else if hovered {
            18.0
        } else {
            8.0
        };
        let pill = Rect::from_min_size(
            pos2(row_rect.min.x, row_rect.center().y - pill_h * 0.5),
            vec2(4.0, pill_h),
        );
        p.rect_filled(
            pill,
            CornerRadius {
                nw: 0,
                sw: 0,
                ne: 4,
                se: 4,
            },
            theme.text_header,
        );
    }

    let icon_rect = Rect::from_center_size(row_rect.center(), vec2(44.0, 44.0));
    let rounding = if selected || hovered { 14 } else { 22 };

    if let Some(t) = tex {
        p.rect_filled(
            icon_rect,
            CornerRadius::same(rounding),
            Color32::from_rgb(0x23, 0x24, 0x2B),
        );
        p.image(
            t.id(),
            icon_rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let fill = if selected || hovered {
            theme.accent
        } else {
            Color32::from_rgb(0x23, 0x24, 0x2B)
        };
        p.rect_filled(icon_rect, CornerRadius::same(rounding), fill);
        if is_home {
            paint_icon(
                p,
                icon_rect.shrink(11.0),
                VectorIcon::Lightning,
                Color32::WHITE,
            );
        } else if let Some(init) = initials {
            p.text(
                icon_rect.center(),
                Align2::CENTER_CENTER,
                init,
                FontId::proportional(14.5),
                if selected || hovered {
                    Color32::WHITE
                } else {
                    theme.text_normal
                },
            );
        }
    }

    if mentions > 0 {
        let label = if mentions > 99 {
            "99+".to_string()
        } else {
            mentions.to_string()
        };
        let badge_w = (label.len() as f32 * 6.5 + 8.0).max(18.0);
        let badge_rect = Rect::from_min_size(
            pos2(icon_rect.max.x - badge_w + 3.0, icon_rect.max.y - 16.0),
            vec2(badge_w, 16.0),
        );
        p.rect_filled(
            badge_rect.expand(2.0),
            CornerRadius::same(10),
            theme.bg_tertiary,
        );
        p.rect_filled(badge_rect, CornerRadius::same(8), theme.red);
        p.text(
            badge_rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.0),
            Color32::WHITE,
        );
    }

    resp.on_hover_text(tooltip)
}

#[allow(clippy::too_many_arguments)]
fn paint_collapsed_folder_pill(
    ui: &mut Ui,
    selected: bool,
    unread: bool,
    mentions: u32,
    folder_accent: Color32,
    mini_items: &[(Option<egui::TextureHandle>, String)],
    tooltip: &str,
    theme: &BuffCordTheme,
) -> egui::Response {
    let (row_rect, resp) = ui.allocate_exact_size(vec2(68.0, 44.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let p = ui.painter();

    if selected || hovered || unread {
        let pill_h = if selected {
            34.0
        } else if hovered {
            18.0
        } else {
            8.0
        };
        let pill = Rect::from_min_size(
            pos2(row_rect.min.x, row_rect.center().y - pill_h * 0.5),
            vec2(4.0, pill_h),
        );
        p.rect_filled(
            pill,
            CornerRadius {
                nw: 0,
                sw: 0,
                ne: 4,
                se: 4,
            },
            theme.text_header,
        );
    }

    let box_rect = Rect::from_center_size(row_rect.center(), vec2(44.0, 44.0));
    let bg = Color32::from_rgba_unmultiplied(
        folder_accent.r(),
        folder_accent.g(),
        folder_accent.b(),
        if hovered || selected { 76 } else { 48 },
    );
    let stroke_col = Color32::from_rgba_unmultiplied(
        folder_accent.r(),
        folder_accent.g(),
        folder_accent.b(),
        if hovered || selected { 160 } else { 90 },
    );
    p.rect_filled(box_rect, CornerRadius::same(14), bg);
    p.rect_stroke(
        box_rect,
        CornerRadius::same(14),
        Stroke::new(1.0_f32, stroke_col),
        egui::StrokeKind::Inside,
    );

    // 2x2 crisp mini server icon grid inside the collapsed folder
    let cell = 15.0;
    let gap = 3.0;
    let grid_origin = pos2(
        box_rect.center().x - (cell + gap * 0.5),
        box_rect.center().y - (cell + gap * 0.5),
    );
    for (idx, (tex, init)) in mini_items.iter().take(4).enumerate() {
        let col = (idx % 2) as f32;
        let row = (idx / 2) as f32;
        let mr = Rect::from_min_size(
            pos2(
                grid_origin.x + col * (cell + gap),
                grid_origin.y + row * (cell + gap),
            ),
            vec2(cell, cell),
        );
        if let Some(t) = tex {
            p.rect_filled(mr, CornerRadius::same(5), Color32::from_rgb(0x23, 0x24, 0x2B));
            p.image(
                t.id(),
                mr,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            p.rect_filled(mr, CornerRadius::same(5), Color32::from_rgb(0x26, 0x28, 0x32));
            let short: String = init.chars().take(1).collect();
            p.text(
                mr.center(),
                Align2::CENTER_CENTER,
                short,
                FontId::proportional(8.5),
                theme.text_header,
            );
        }
    }

    if mentions > 0 {
        let label = if mentions > 99 {
            "99+".to_string()
        } else {
            mentions.to_string()
        };
        let badge_w = (label.len() as f32 * 6.5 + 8.0).max(18.0);
        let badge_rect = Rect::from_min_size(
            pos2(box_rect.max.x - badge_w + 3.0, box_rect.max.y - 16.0),
            vec2(badge_w, 16.0),
        );
        p.rect_filled(
            badge_rect.expand(2.0),
            CornerRadius::same(10),
            theme.bg_tertiary,
        );
        p.rect_filled(badge_rect, CornerRadius::same(8), theme.red);
        p.text(
            badge_rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.0),
            Color32::WHITE,
        );
    }

    resp.on_hover_text(format!("{tooltip} — click to expand"))
}

#[allow(clippy::too_many_arguments)]
fn paint_folder_child_guild(
    ui: &mut Ui,
    selected: bool,
    unread: bool,
    mentions: u32,
    tex: Option<&egui::TextureHandle>,
    initials: &str,
    tooltip: &str,
    theme: &BuffCordTheme,
) -> egui::Response {
    let (icon_rect, resp) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let p = ui.painter();
    let rounding = if selected || hovered { 13 } else { 21 };

    if let Some(t) = tex {
        p.rect_filled(
            icon_rect,
            CornerRadius::same(rounding),
            Color32::from_rgb(0x23, 0x24, 0x2B),
        );
        p.image(
            t.id(),
            icon_rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let fill = if selected || hovered {
            theme.accent
        } else {
            Color32::from_rgb(0x23, 0x24, 0x2B)
        };
        p.rect_filled(icon_rect, CornerRadius::same(rounding), fill);
        p.text(
            icon_rect.center(),
            Align2::CENTER_CENTER,
            initials,
            FontId::proportional(13.5),
            if selected || hovered {
                Color32::WHITE
            } else {
                theme.text_normal
            },
        );
    }

    if selected {
        p.rect_stroke(
            icon_rect.expand(1.5),
            CornerRadius::same(rounding + 1),
            Stroke::new(2.0_f32, theme.text_header),
            egui::StrokeKind::Outside,
        );
    } else if unread {
        p.circle_filled(
            pos2(icon_rect.min.x + 4.0, icon_rect.min.y + 4.0),
            3.5,
            theme.text_header,
        );
    }

    if mentions > 0 {
        let label = if mentions > 99 {
            "99+".to_string()
        } else {
            mentions.to_string()
        };
        let badge_w = (label.len() as f32 * 6.0 + 8.0).max(16.0);
        let badge_rect = Rect::from_min_size(
            pos2(icon_rect.max.x - badge_w + 2.0, icon_rect.max.y - 15.0),
            vec2(badge_w, 15.0),
        );
        p.rect_filled(badge_rect, CornerRadius::same(7), theme.red);
        p.text(
            badge_rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(9.5),
            Color32::WHITE,
        );
    }

    resp.on_hover_text(tooltip)
}

// ============================================================================
// 3. CHANNEL / DM SIDEBAR WITH 100% PINNED FLOATING USER DOCK
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn render_channel_sidebar<F>(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    egui::SidePanel::left("bc_channel_sidebar")
        .exact_width(246.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme.bg_secondary)
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .corner_radius(CornerRadius {
                    nw: 10,
                    ne: 0,
                    sw: 0,
                    se: 0,
                }),
        )
        .show(ctx, |ui| {
            // A) Pinned Sidebar Header (48px exact)
            egui::TopBottomPanel::top("bc_sb_header")
                .exact_height(48.0)
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(theme.bg_secondary)
                        .inner_margin(Margin::symmetric(12, 8)),
                )
                .show_inside(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        if let Some(guild) = state.current_guild() {
                            let name = guild.name.clone();
                            let count = guild.channels.len();
                            ui.label(
                                RichText::new(name)
                                    .strong()
                                    .size(14.5)
                                    .color(theme.text_header),
                            );
                            if count > 0 {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    pill_badge(
                                        ui,
                                        &format!("{count} ch"),
                                        Color32::from_rgb(0x24, 0x25, 0x2D),
                                        theme.text_muted,
                                    );
                                });
                            }
                        } else {
                            // Sleek DM filter box
                            Frame::new()
                                .fill(theme.bg_tertiary)
                                .corner_radius(CornerRadius::same(6))
                                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                                .inner_margin(Margin::symmetric(8, 5))
                                .show(ui, |ui| {
                                    ui.add(
                                        TextEdit::singleline(&mut state.dm_filter)
                                            .frame(false)
                                            .desired_width(ui.available_width())
                                            .hint_text(
                                                RichText::new("Find or start a conversation")
                                                    .size(12.0)
                                                    .color(theme.text_muted),
                                            ),
                                    );
                                });
                        }
                    });
                });

            // B) Pinned Floating Bottom User Dock (62px exact — GUARANTEED pinned to bottom!)
            egui::TopBottomPanel::bottom("bc_sb_user_dock")
                .exact_height(62.0)
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(theme.bg_secondary)
                        .inner_margin(Margin::symmetric(8, 6)),
                )
                .show_inside(ui, |ui| {
                    Frame::new()
                        .fill(theme.bg_user_panel)
                        .corner_radius(CornerRadius::same(8))
                        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_height(38.0);
                            ui.horizontal_centered(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;

                                let self_snap = state.self_user.clone();
                                let (uid, dname, uname, av_url, init) = if let Some(u) = &self_snap
                                {
                                    (
                                        u.id.clone(),
                                        u.display_name().to_string(),
                                        u.username.clone(),
                                        u.avatar_url(64),
                                        u.initial(),
                                    )
                                } else {
                                    (
                                        "0".to_string(),
                                        "Connecting".to_string(),
                                        "buffcord".to_string(),
                                        None,
                                        "B".to_string(),
                                    )
                                };

                                let av_tex = av_url.as_deref().and_then(|url| {
                                    images
                                        .get_or_request(url, ImageKind::Avatar, rt, on_image.clone())
                                        .cloned()
                                });

                                if paint_avatar(
                                    ui,
                                    32.0,
                                    av_tex.as_ref(),
                                    &uid,
                                    &init,
                                    Some((state.self_status, theme.bg_user_panel)),
                                    &theme,
                                )
                                .on_hover_text("Change online status")
                                .clicked()
                                {
                                    state.show_status_menu = !state.show_status_menu;
                                    state.show_account_menu = false;
                                }

                                // Name + @username cleanly clipped so it NEVER overflows or splits
                                let name_w = (ui.available_width() - 62.0).max(60.0);
                                ui.allocate_ui_with_layout(
                                    vec2(name_w, 34.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let name_resp = ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(&dname)
                                                        .strong()
                                                        .size(12.5)
                                                        .color(theme.text_header),
                                                )
                                                .truncate()
                                                .sense(Sense::click()),
                                            )
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text("Switch Discord accounts");
                                        if name_resp.clicked() {
                                            state.show_account_menu = !state.show_account_menu;
                                            state.show_status_menu = false;
                                        }

                                        let sub_text = format!("@{uname}");
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(sub_text)
                                                    .size(10.5)
                                                    .color(theme.text_muted),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );

                                // Right-aligned dock icons (Account Switcher + Settings Gear)
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    if icon_button(
                                        ui,
                                        VectorIcon::Gear,
                                        26.0,
                                        state.show_settings,
                                        "User & BuffCord Settings",
                                        &theme,
                                    )
                                    .clicked()
                                    {
                                        state.show_settings = true;
                                    }
                                    if icon_button(
                                        ui,
                                        VectorIcon::Users,
                                        26.0,
                                        state.show_account_menu,
                                        "Switch Accounts",
                                        &theme,
                                    )
                                    .clicked()
                                    {
                                        state.show_account_menu = !state.show_account_menu;
                                        state.show_status_menu = false;
                                    }
                                });
                            });
                        });
                });

            // C) Middle Scrollable Channel / DM List (guaranteed exact remaining height!)
            egui::CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(theme.bg_secondary)
                        .inner_margin(Margin::symmetric(8, 4)),
                )
                .show_inside(ui, |ui| {
                    hairline_h(ui, theme.border_subtle);
                    ui.add_space(6.0);

                    ScrollArea::vertical()
                        .id_salt("bc_sb_list_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if state.selected_guild_id.is_none() {
                                render_dm_sidebar_body(ui, state, images, rt, on_image, actions);
                            } else {
                                render_guild_sidebar_body(ui, state, config, actions);
                            }
                        });
                });
        });
}

fn render_dm_sidebar_body<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();

    // Friends & Quests nav buttons
    let pending_count = state.relationships.iter().filter(|r| r.kind == 3).count();
    let friends_active = state.main_view == MainView::Friends;
    if sidebar_nav_row(
        ui,
        VectorIcon::Users,
        "Friends",
        friends_active,
        if pending_count > 0 {
            Some(pending_count as u32)
        } else {
            None
        },
        &theme,
    )
    .clicked()
    {
        state.main_view = MainView::Friends;
    }

    let quests_active = state.main_view == MainView::Quests;
    if sidebar_nav_row(ui, VectorIcon::Quest, "Quests", quests_active, None, &theme).clicked() {
        state.main_view = MainView::Quests;
        if state.quests.is_empty() && !state.quests_loading {
            state.quests_loading = true;
            actions.push(UiAction::LoadQuests);
        }
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.label(
            RichText::new("DIRECT MESSAGES")
                .strong()
                .size(10.5)
                .color(theme.text_muted),
        );
    });
    ui.add_space(4.0);

    let filter = state.dm_filter.trim().to_lowercase();
    let dms: Vec<DiscordChannel> = state
        .dm_channels
        .iter()
        .filter(|dm| {
            filter.is_empty()
                || dm.display_name().to_lowercase().contains(&filter)
                || dm
                    .recipients
                    .iter()
                    .any(|r| r.username.to_lowercase().contains(&filter))
        })
        .cloned()
        .collect();

    if dms.is_empty() {
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            let msg = if state.dm_channels.is_empty() {
                if state.gateway_status == "Connected" {
                    "No direct messages yet"
                } else {
                    "Loading conversations..."
                }
            } else {
                "No matching DMs"
            };
            ui.label(RichText::new(msg).size(12.0).color(theme.text_muted));
        });
        return;
    }

    for dm in dms {
        let selected = state.main_view == MainView::Chat
            && state.selected_guild_id.is_none()
            && state.selected_channel_id.as_deref() == Some(dm.id.as_str());
        let unread = state.read_state.is_unread(&dm.id);
        let mentions = state.read_state.mentions(&dm.id);
        let title = dm.display_name();

        let (peer_id, av_url, init, peer_status, subtitle) = if let Some(r) = dm.recipients.first()
        {
            let pres = state.presences.get(&r.id);
            let st = pres.map(|p| p.status).unwrap_or(PresenceStatus::Offline);
            let sub = pres.and_then(|p| p.custom_status.clone().or_else(|| p.activity_name.clone()));
            (
                r.id.clone(),
                r.avatar_url(64),
                r.initial(),
                Some(st),
                sub,
            )
        } else {
            (
                dm.id.clone(),
                None,
                title.chars().next().unwrap_or('D').to_uppercase().to_string(),
                None,
                Some(format!("{} members", dm.recipients.len().max(2))),
            )
        };

        let row_h = 42.0;
        let expected_row = Rect::from_min_size(
            ui.cursor().min,
            vec2(ui.available_width(), row_h),
        );
        let av_tex = av_url.as_deref().and_then(|url| {
            visible_image_texture(
                ui, images, url, ImageKind::Avatar, expected_row, rt, on_image,
            )
        });

        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let hovered = resp.hovered();
        let bg = if selected {
            theme.bg_modifier_selected
        } else if hovered {
            theme.bg_modifier_hover
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
        }

        let ring_bg = if bg == Color32::TRANSPARENT {
            theme.bg_secondary
        } else {
            bg
        };

        let mut child_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(8.0, 4.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        child_ui.spacing_mut().item_spacing.x = 9.0;
        let _ = paint_avatar(
            &mut child_ui,
            30.0,
            av_tex.as_ref(),
            &peer_id,
            &init,
            peer_status.map(|s| (s, ring_bg)),
            &theme,
        );

        let text_w = (child_ui.available_width() - if mentions > 0 { 28.0 } else { 4.0 }).max(40.0);
        child_ui.allocate_ui_with_layout(
            vec2(text_w, 32.0),
            Layout::top_down(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let name_color = if selected || unread || hovered {
                    theme.text_header
                } else {
                    theme.text_muted
                };
                let mut rt_name = RichText::new(&title).size(13.0).color(name_color);
                if unread || selected {
                    rt_name = rt_name.strong();
                }
                ui.add(egui::Label::new(rt_name).truncate());
                if let Some(sub) = subtitle {
                    ui.add(
                        egui::Label::new(
                            RichText::new(sub).size(10.5).color(theme.text_muted),
                        )
                        .truncate(),
                    );
                }
            },
        );

        if mentions > 0 {
            let b = Rect::from_center_size(
                pos2(rect.max.x - 16.0, rect.center().y),
                vec2(18.0, 16.0),
            );
            ui.painter()
                .rect_filled(b, CornerRadius::same(8), theme.red);
            ui.painter().text(
                b.center(),
                Align2::CENTER_CENTER,
                mentions.to_string(),
                FontId::proportional(10.0),
                Color32::WHITE,
            );
        } else if unread && !selected {
            ui.painter().circle_filled(
                pos2(rect.max.x - 10.0, rect.center().y),
                3.5,
                theme.text_header,
            );
        }

        if resp.clicked() {
            state.selected_guild_id = None;
            state.selected_channel_id = Some(dm.id.clone());
            state.main_view = MainView::Chat;
            state.scroll_to_bottom = true;
            actions.push(UiAction::SelectChannel {
                guild_id: None,
                channel_id: dm.id,
            });
        }
    }
}

fn sidebar_nav_row(
    ui: &mut Ui,
    icon: VectorIcon,
    label: &str,
    active: bool,
    badge: Option<u32>,
    theme: &BuffCordTheme,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let p = ui.painter();
    if active || hovered {
        p.rect_filled(
            rect,
            CornerRadius::same(6),
            if active {
                theme.bg_modifier_selected
            } else {
                theme.bg_modifier_hover
            },
        );
    }
    let fg = if active || hovered {
        theme.text_header
    } else {
        theme.text_muted
    };
    let ico_r = Rect::from_min_size(pos2(rect.min.x + 10.0, rect.center().y - 9.0), vec2(18.0, 18.0));
    paint_icon(p, ico_r, icon, fg);
    p.text(
        pos2(rect.min.x + 38.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.5),
        fg,
    );
    if let Some(n) = badge {
        let br = Rect::from_center_size(pos2(rect.max.x - 16.0, rect.center().y), vec2(18.0, 16.0));
        p.rect_filled(br, CornerRadius::same(8), theme.red);
        p.text(
            br.center(),
            Align2::CENTER_CENTER,
            n.to_string(),
            FontId::proportional(10.0),
            Color32::WHITE,
        );
    }
    resp
}

fn render_guild_sidebar_body(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    actions: &mut Vec<UiAction>,
) {
    let theme = state.theme.clone();
    let Some(guild) = state.current_guild().cloned() else {
        return;
    };

    if guild.channels.is_empty() {
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("Loading channels...")
                    .size(12.5)
                    .color(theme.text_muted),
            );
            ui.add_space(8.0);
            if secondary_button(ui, "Refresh Channels", &theme).clicked() {
                actions.push(UiAction::FetchGuildChannels(guild.id.clone()));
            }
        });
        return;
    }

    let prefetch_enabled = config.is_plugin_enabled("prefetch_hover");

    // Top-level uncategorized channels first
    let uncategorized: Vec<&DiscordChannel> = guild
        .channels
        .iter()
        .filter(|c| !c.is_category() && c.parent_id.is_none())
        .collect();
    for ch in uncategorized {
        render_channel_row(ui, &guild.id, ch, state, prefetch_enabled, actions);
    }

    // Categorized channels
    let mut categories: Vec<&DiscordChannel> = guild
        .channels
        .iter()
        .filter(|c| c.is_category())
        .collect();
    categories.sort_by_key(|c| c.position);

    for cat in categories {
        let collapsed = state.collapsed_categories.contains(&cat.id);
        let children: Vec<&DiscordChannel> = guild
            .channels
            .iter()
            .filter(|c| c.parent_id.as_deref() == Some(cat.id.as_str()))
            .collect();
        if children.is_empty() {
            continue;
        }

        ui.add_space(10.0);
        let (cat_rect, cat_resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
        let cat_resp = cat_resp.on_hover_cursor(CursorIcon::PointingHand);
        let cat_col = if cat_resp.hovered() {
            theme.text_header
        } else {
            theme.text_muted
        };
        let chev_r = Rect::from_min_size(pos2(cat_rect.min.x + 2.0, cat_rect.center().y - 5.0), vec2(10.0, 10.0));
        paint_icon(
            ui.painter(),
            chev_r,
            if collapsed {
                VectorIcon::ChevronRight
            } else {
                VectorIcon::ChevronDown
            },
            cat_col,
        );
        ui.painter().text(
            pos2(cat_rect.min.x + 16.0, cat_rect.center().y),
            Align2::LEFT_CENTER,
            cat.name.to_uppercase(),
            FontId::proportional(10.5),
            cat_col,
        );
        if cat_resp.clicked() {
            if collapsed {
                state.collapsed_categories.remove(&cat.id);
            } else {
                state.collapsed_categories.insert(cat.id.clone());
            }
        }

        if !collapsed {
            for ch in children {
                render_channel_row(ui, &guild.id, ch, state, prefetch_enabled, actions);
            }
        }
    }
}

fn render_channel_row(
    ui: &mut Ui,
    guild_id: &str,
    ch: &DiscordChannel,
    state: &mut BuffCordUiState,
    prefetch_enabled: bool,
    actions: &mut Vec<UiAction>,
) {
    let theme = &state.theme;
    let selected = state.selected_channel_id.as_deref() == Some(ch.id.as_str())
        && state.main_view == MainView::Chat;
    let unread = state.read_state.is_unread(&ch.id);
    let mentions = state.read_state.mentions(&ch.id);

    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let p = ui.painter();

    if selected || hovered {
        p.rect_filled(
            rect,
            CornerRadius::same(6),
            if selected {
                theme.bg_modifier_selected
            } else {
                theme.bg_modifier_hover
            },
        );
    }

    if unread && !selected {
        p.circle_filled(
            pos2(rect.min.x + 2.0, rect.center().y),
            2.6,
            theme.text_header,
        );
    }

    let icon = if ch.is_voice_like() {
        VectorIcon::Speaker
    } else {
        VectorIcon::Hash
    };
    let icon_col = if selected {
        theme.text_header
    } else {
        theme.text_muted
    };
    let text_col = if selected || unread || hovered {
        theme.text_header
    } else {
        theme.text_muted
    };

    let ico_r = Rect::from_min_size(pos2(rect.min.x + 8.0, rect.center().y - 7.5), vec2(15.0, 15.0));
    paint_icon(p, ico_r, icon, icon_col);

    let label_x = rect.min.x + 28.0;
    let max_label_w = (rect.max.x - label_x - if mentions > 0 { 26.0 } else { 8.0 }).max(30.0);
    let mut galley = p.layout_no_wrap(
        ch.name.clone(),
        FontId::proportional(13.5),
        text_col,
    );
    if galley.size().x > max_label_w {
        let mut s = ch.name.clone();
        while s.len() > 3 {
            s.pop();
            let cand = format!("{s}...");
            let g = p.layout_no_wrap(cand, FontId::proportional(13.5), text_col);
            if g.size().x <= max_label_w {
                galley = g;
                break;
            }
        }
    }
    p.galley(
        pos2(label_x, rect.center().y - galley.size().y * 0.5),
        galley,
        text_col,
    );

    if mentions > 0 {
        let b = Rect::from_center_size(pos2(rect.max.x - 14.0, rect.center().y), vec2(18.0, 16.0));
        p.rect_filled(b, CornerRadius::same(8), theme.red);
        p.text(
            b.center(),
            Align2::CENTER_CENTER,
            mentions.to_string(),
            FontId::proportional(10.0),
            Color32::WHITE,
        );
    }

    if hovered
        && prefetch_enabled
        && ch.is_text_like()
        && !state.messages.contains_key(&ch.id)
        && !state.loading_channels.contains(&ch.id)
        && !state.channel_errors.contains_key(&ch.id)
        && state.loading_channels.is_empty()
        && state
            .last_prefetch_at
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(1200))
    {
        state.last_prefetch_at = Some(Instant::now());
        actions.push(UiAction::PrefetchChannel(ch.id.clone()));
    }

    if resp.clicked() {
        if ch.is_voice_like() {
            actions.push(UiAction::OpenCallWindow {
                guild_id: Some(guild_id.to_string()),
                channel_id: ch.id.clone(),
                label: format!("Voice: {}", ch.name),
            });
        } else {
            state.selected_channel_id = Some(ch.id.clone());
            state
                .last_channel_by_guild
                .insert(guild_id.to_string(), ch.id.clone());
            state.main_view = MainView::Chat;
            state.scroll_to_bottom = true;
            actions.push(UiAction::SelectChannel {
                guild_id: Some(guild_id.to_string()),
                channel_id: ch.id.clone(),
            });
        }
    }
}

// ============================================================================
// 4. RIGHT MEMBER LIST SIDEBAR (236px)
// ============================================================================

fn render_member_list<F>(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    let Some(gid) = state.selected_guild_id.clone() else {
        return;
    };

    egui::SidePanel::right("bc_member_list")
        .exact_width(236.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme.bg_secondary)
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .inner_margin(Margin::symmetric(10, 10)),
        )
        .show(ctx, |ui| {
            let rows = state.member_lists.get(&gid).cloned().unwrap_or_default();
            if rows.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("MEMBERS")
                        .strong()
                        .size(10.5)
                        .color(theme.text_muted),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Select a channel to sync live members.")
                        .size(12.0)
                        .color(theme.text_muted),
                );
                return;
            }

            ScrollArea::vertical()
                .id_salt("bc_members_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for row in rows {
                        match row {
                            MemberListRow::Group { label, count } => {
                                ui.add_space(10.0);
                                ui.label(
                                    RichText::new(format!("{} — {}", label.to_uppercase(), count))
                                        .strong()
                                        .size(10.5)
                                        .color(theme.text_muted),
                                );
                                ui.add_space(3.0);
                            }
                            MemberListRow::Member {
                                user_id,
                                nick,
                                role_color,
                            } => {
                                let user = state.users.get(&user_id).cloned();
                                let display = nick
                                    .or_else(|| user.as_ref().map(|u| u.display_name().to_string()))
                                    .unwrap_or_else(|| user_id.clone());
                                let av_url = user.as_ref().and_then(|u| u.avatar_url(64));
                                let init = user
                                    .as_ref()
                                    .map(|u| u.initial())
                                    .unwrap_or_else(|| "?".to_string());
                                let pres = state.presences.get(&user_id);
                                let st = pres.map(|p| p.status).unwrap_or(PresenceStatus::Offline);
                                let sub = pres.and_then(|p| {
                                    p.custom_status
                                        .clone()
                                        .or_else(|| p.activity_name.clone())
                                });

                                let av_tex = av_url.as_deref().and_then(|url| {
                                    images
                                        .get_or_request(url, ImageKind::Avatar, rt, on_image.clone())
                                        .cloned()
                                });

                                let (rect, resp) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 40.0),
                                    Sense::click(),
                                );
                                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                                let bg = if resp.hovered() {
                                    theme.bg_modifier_hover
                                } else {
                                    Color32::TRANSPARENT
                                };
                                if bg != Color32::TRANSPARENT {
                                    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
                                }
                                let ring_bg = if bg == Color32::TRANSPARENT {
                                    theme.bg_secondary
                                } else {
                                    bg
                                };

                                let mut child = ui.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(rect.shrink2(vec2(6.0, 4.0)))
                                        .layout(Layout::left_to_right(Align::Center)),
                                );
                                child.spacing_mut().item_spacing.x = 9.0;
                                let _ = paint_avatar(
                                    &mut child,
                                    30.0,
                                    av_tex.as_ref(),
                                    &user_id,
                                    &init,
                                    Some((st, ring_bg)),
                                    &theme,
                                );

                                let name_col = role_color
                                    .filter(|&c| c != 0)
                                    .map(rgb_from_u32)
                                    .unwrap_or_else(|| {
                                        if st == PresenceStatus::Offline {
                                            theme.text_muted
                                        } else {
                                            theme.text_normal
                                        }
                                    });
                                let tw = child.available_width().max(40.0);
                                child.allocate_ui_with_layout(
                                    vec2(tw, 30.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&display)
                                                    .size(13.0)
                                                    .color(name_col),
                                            )
                                            .truncate(),
                                        );
                                        if let Some(sub_txt) = sub {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(sub_txt)
                                                        .size(10.5)
                                                        .color(theme.text_muted),
                                                )
                                                .truncate(),
                                            );
                                        }
                                    },
                                );

                                if resp.clicked() {
                                    actions.push(UiAction::OpenUserProfile {
                                        user_id,
                                        guild_id: Some(gid.clone()),
                                    });
                                }
                            }
                        }
                    }
                });
        });
}

// ============================================================================
// 5. MAIN CENTER PANEL (CHAT / FRIENDS / QUESTS)
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn render_center_panel<F>(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme.bg_primary))
        .show(ctx, |ui| match state.main_view {
            MainView::Friends => render_friends_view(ui, state, images, rt, on_image, actions),
            MainView::Quests => render_quests_view(ui, state, actions),
            MainView::Chat => render_chat_view(ui, state, config, images, rt, on_image, actions),
        });
}

#[allow(clippy::too_many_arguments)]
fn render_chat_view<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    let current_ch = state.current_channel().cloned();

    // A) Pinned Chat Header (48px exact)
    egui::TopBottomPanel::top("bc_chat_header")
        .exact_height(48.0)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme.bg_primary)
                .inner_margin(Margin::symmetric(16, 8)),
        )
        .show_inside(ui, |ui| {
            ui.horizontal_centered(|ui| {
                if let Some(ch) = &current_ch {
                    let is_dm = ch.guild_id.is_none();
                    if !is_dm {
                        let (ir, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        paint_icon(ui.painter(), ir, VectorIcon::Hash, theme.text_muted);
                    }
                    ui.label(
                        RichText::new(ch.display_name())
                            .strong()
                            .size(15.0)
                            .color(theme.text_header),
                    );
                    if let Some(topic) = &ch.topic {
                        if !topic.trim().is_empty() {
                            ui.add_space(6.0);
                            ui.label(RichText::new("|").color(theme.border_subtle));
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(topic).size(12.0).color(theme.text_muted),
                                )
                                .truncate(),
                            );
                        }
                    }

                    // Right action toolbar
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;

                        // Sleek dark Search pill
                        Frame::new()
                            .fill(theme.bg_tertiary)
                            .corner_radius(CornerRadius::same(6))
                            .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                            .inner_margin(Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let resp = ui.add(
                                        TextEdit::singleline(&mut state.search_query)
                                            .frame(false)
                                            .desired_width(136.0)
                                            .hint_text(
                                                RichText::new("Search")
                                                    .size(12.0)
                                                    .color(theme.text_muted),
                                            ),
                                    );
                                    if resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(Key::Enter))
                                        && !state.search_query.trim().is_empty()
                                    {
                                        state.show_search_results = true;
                                        state.search_loading = true;
                                        actions.push(UiAction::SearchMessages {
                                            guild_id: state.selected_guild_id.clone(),
                                            channel_id: ch.id.clone(),
                                            query: state.search_query.trim().to_string(),
                                        });
                                    }
                                    let (sr, _) =
                                        ui.allocate_exact_size(vec2(13.0, 13.0), Sense::hover());
                                    paint_icon(
                                        ui.painter(),
                                        sr,
                                        VectorIcon::Search,
                                        theme.text_muted,
                                    );
                                });
                            });

                        if state.selected_guild_id.is_some()
                            && icon_button(
                                ui,
                                VectorIcon::Users,
                                28.0,
                                state.show_member_list,
                                "Toggle Member List",
                                &theme,
                            )
                            .clicked()
                        {
                            state.show_member_list = !state.show_member_list;
                        }

                        if icon_button(
                            ui,
                            VectorIcon::Pin,
                            28.0,
                            state.show_pins,
                            "Pinned Messages",
                            &theme,
                        )
                        .clicked()
                        {
                            state.show_pins = !state.show_pins;
                            if state.show_pins {
                                state.pins_loading = true;
                                actions.push(UiAction::LoadPins(ch.id.clone()));
                            }
                        }

                        if icon_button(
                            ui,
                            VectorIcon::VideoCall,
                            28.0,
                            state.call_window_open,
                            "Start Voice / Video / Screen Share Call (on-demand popup)",
                            &theme,
                        )
                        .clicked()
                        {
                            actions.push(UiAction::OpenCallWindow {
                                guild_id: ch.guild_id.clone(),
                                channel_id: ch.id.clone(),
                                label: format!("Call: {}", ch.display_name()),
                            });
                        }
                    });
                } else {
                    ui.label(
                        RichText::new("BuffCord")
                            .strong()
                            .size(15.0)
                            .color(theme.text_header),
                    );
                }
            });
        });

    // B) Pinned Composer Dock at bottom (only when a channel is selected)
    if let Some(ch) = current_ch.clone() {
        egui::TopBottomPanel::bottom("bc_chat_composer")
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(theme.bg_primary)
                    .inner_margin(Margin {
                        left: 16,
                        right: 16,
                        top: 4,
                        bottom: 14,
                    }),
            )
            .show_inside(ui, |ui| {
                render_composer_dock(ui, state, &ch, actions);
            });
    }

    // C) Main Scrollable Message Feed
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme.bg_primary))
        .show_inside(ui, |ui| {
            hairline_h(ui, theme.border_subtle);

            // Active Call banner (if call popup is open)
            if state.call_window_open {
                Frame::new()
                    .fill(Color32::from_rgb(0x16, 0x2B, 0x1E))
                    .inner_margin(Margin::symmetric(16, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let secs = state
                                .call_started_at
                                .map(|t| t.elapsed().as_secs())
                                .unwrap_or(0);
                            pill_badge(ui, "LIVE CALL", theme.green, Color32::WHITE);
                            ui.label(
                                RichText::new(format!(
                                    "{} — {:02}:{:02}",
                                    state.call_label,
                                    secs / 60,
                                    secs % 60
                                ))
                                .strong()
                                .size(12.5)
                                .color(Color32::from_rgb(0xA6, 0xF4, 0xC5)),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if danger_button(ui, "Disconnect & Free RAM", &theme).clicked() {
                                    actions.push(UiAction::CloseCallWindow);
                                }
                            });
                        });
                    });
            }

            let Some(ch) = current_ch else {
                render_empty_chat_welcome(ui, state, actions);
                return;
            };

            let cid = ch.id.clone();
            let msgs = state.messages.get(&cid).cloned().unwrap_or_default();
            let is_loading = state.loading_channels.contains(&cid);
            let channel_err = state.channel_errors.get(&cid).cloned();
            let hide_blocked = config.is_plugin_enabled("hide_blocked");
            let blocked: HashSet<String> = if hide_blocked {
                state
                    .blocked_user_ids()
                    .into_iter()
                    .map(|s| s.to_string())
                    .collect()
            } else {
                HashSet::new()
            };
            let self_uid = state
                .self_user
                .as_ref()
                .map(|u| u.id.clone())
                .unwrap_or_default();

            let wants_scroll_bottom = state.scroll_to_bottom;
            state.scroll_to_bottom = false;

            ScrollArea::vertical()
                .id_salt(("bc_msg_scroll", &cid))
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                ui.add_space(16.0);

                // Channel intro hero + load older / error retry banner
                Frame::new()
                    .inner_margin(Margin::symmetric(18, 4))
                    .show(ui, |ui| {
                        if !msgs.is_empty() {
                            if let Some(first) = msgs.first() {
                                if secondary_button(ui, "Load older messages", &theme).clicked() {
                                    actions.push(UiAction::LoadOlderMessages {
                                        channel_id: cid.clone(),
                                        before_id: first.id.clone(),
                                    });
                                }
                                ui.add_space(10.0);
                            }
                        } else if is_loading {
                            ui.label(
                                RichText::new("Loading messages...")
                                    .size(13.0)
                                    .color(theme.text_muted),
                            );
                        } else if let Some(err) = &channel_err {
                            Frame::new()
                                .fill(theme.bg_secondary)
                                .corner_radius(CornerRadius::same(8))
                                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                                .inner_margin(Margin::same(14))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new("Unable to load messages")
                                                .strong()
                                                .size(14.5)
                                                .color(theme.text_header),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(err)
                                                .size(12.5)
                                                .color(theme.text_muted),
                                        );
                                        ui.add_space(8.0);
                                        if secondary_button(ui, "Retry", &theme).clicked() {
                                            state.channel_errors.remove(&cid);
                                            actions.push(UiAction::SelectChannel {
                                                guild_id: state.selected_guild_id.clone(),
                                                channel_id: cid.clone(),
                                            });
                                        }
                                    });
                                });
                        } else {
                            ui.label(
                                RichText::new(format!("Welcome to {}!", ch.display_name()))
                                    .strong()
                                    .size(22.0)
                                    .color(theme.text_header),
                            );
                            ui.label(
                                RichText::new("This is the start of the conversation.")
                                    .size(13.0)
                                    .color(theme.text_muted),
                            );
                        }
                    });

                let mut prev_author_id: Option<String> = None;
                let mut prev_ts_prefix: Option<String> = None;

                for msg in &msgs {
                    if blocked.contains(&msg.author.id) {
                        continue;
                    }

                    // Group consecutive messages from the same author on the same minute window
                    let ts_prefix: String = msg.timestamp.chars().take(16).collect();
                    let is_grouped = msg.reply_to.is_none()
                        && prev_author_id.as_deref() == Some(msg.author.id.as_str())
                        && prev_ts_prefix.as_deref() == Some(ts_prefix.as_str());

                    render_message_row(
                        ui,
                        msg,
                        is_grouped,
                        &self_uid,
                        state,
                        config,
                        images,
                        rt,
                        on_image,
                        actions,
                    );

                    prev_author_id = Some(msg.author.id.clone());
                    prev_ts_prefix = Some(ts_prefix);
                }

                ui.add_space(12.0);
                if wants_scroll_bottom {
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
        });
}

fn render_empty_chat_welcome(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    actions: &mut Vec<UiAction>,
) {
    let theme = state.theme.clone();
    ui.centered_and_justified(|ui| {
        Frame::new()
            .fill(theme.bg_secondary)
            .corner_radius(CornerRadius::same(12))
            .stroke(Stroke::new(1.0_f32, theme.border_subtle))
            .inner_margin(Margin::same(28))
            .show(ui, |ui| {
                ui.set_max_width(380.0);
                ui.vertical_centered(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
                    ui.painter()
                        .rect_filled(ir, CornerRadius::same(14), theme.accent);
                    paint_icon(
                        ui.painter(),
                        ir.shrink(11.0),
                        VectorIcon::Lightning,
                        Color32::WHITE,
                    );
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("Welcome to BuffCord")
                            .strong()
                            .size(19.0)
                            .color(theme.text_header),
                    );
                    ui.add_space(4.0);
                    let sub = if state.gateway_status == "Connected" {
                        "Pick a server on the left or open a Direct Message to start chatting."
                    } else {
                        "Syncing your Discord servers, Direct Messages, and friends..."
                    };
                    ui.label(RichText::new(sub).size(13.0).color(theme.text_muted));
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, "Open Friends", &theme).clicked() {
                            state.main_view = MainView::Friends;
                        }
                        if secondary_button(ui, "BuffCord Settings", &theme).clicked() {
                            state.show_settings = true;
                        }
                        if secondary_button(ui, "Quests", &theme).clicked() {
                            state.main_view = MainView::Quests;
                            if state.quests.is_empty() && !state.quests_loading {
                                state.quests_loading = true;
                                actions.push(UiAction::LoadQuests);
                            }
                        }
                    });
                });
            });
    });
}

#[allow(clippy::too_many_arguments)]
fn render_message_row<F>(
    ui: &mut Ui,
    msg: &DiscordMessage,
    grouped: bool,
    self_uid: &str,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    let is_mine = msg.author.id == self_uid;

    let top_pad = if grouped { 2 } else { 10 };
    let row_resp = Frame::new()
        .fill(if msg.mentions_me {
            Color32::from_rgb(0x2B, 0x26, 0x20)
        } else {
            Color32::TRANSPARENT
        })
        .inner_margin(Margin {
            left: 16,
            right: 18,
            top: top_pad,
            bottom: 3,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Optional reply preview line above message
            if let Some(rep) = &msg.reply_to {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    let (lr, _) = ui.allocate_exact_size(vec2(24.0, 12.0), Sense::hover());
                    let p = ui.painter();
                    let col = theme.border_subtle;
                    p.line_segment(
                        [pos2(lr.min.x + 2.0, lr.max.y), pos2(lr.min.x + 2.0, lr.center().y)],
                        Stroke::new(1.5_f32, col),
                    );
                    p.line_segment(
                        [pos2(lr.min.x + 2.0, lr.center().y), pos2(lr.max.x, lr.center().y)],
                        Stroke::new(1.5_f32, col),
                    );
                    ui.label(
                        RichText::new(format!("@{}", rep.author_name))
                            .strong()
                            .size(11.5)
                            .color(theme.text_header),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&rep.content)
                                .size(11.5)
                                .color(theme.text_muted),
                        )
                        .truncate(),
                    );
                });
                ui.add_space(2.0);
            }

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;

                // Left gutter (38px avatar or blank gutter for grouped follow-up)
                if !grouped {
                    let av_tex = msg.author.avatar_url(64).and_then(|url| {
                        images
                            .get_or_request(&url, ImageKind::Avatar, rt, on_image.clone())
                            .cloned()
                    });
                    if paint_avatar(
                        ui,
                        38.0,
                        av_tex.as_ref(),
                        &msg.author.id,
                        &msg.author.initial(),
                        None,
                        &theme,
                    )
                    .clicked()
                    {
                        actions.push(UiAction::OpenUserProfile {
                            user_id: msg.author.id.clone(),
                            guild_id: state.selected_guild_id.clone(),
                        });
                    }
                } else {
                    ui.allocate_exact_size(vec2(38.0, 18.0), Sense::hover());
                }

                // Right message body (STRICTLY vertical!)
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;

                    if !grouped {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let name_resp = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(msg.author.display_name())
                                            .strong()
                                            .size(14.0)
                                            .color(theme.text_header),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if name_resp.clicked() {
                                actions.push(UiAction::OpenUserProfile {
                                    user_id: msg.author.id.clone(),
                                    guild_id: state.selected_guild_id.clone(),
                                });
                            }

                            if msg.author.bot {
                                pill_badge(ui, "APP", theme.accent, Color32::WHITE);
                            }

                            ui.label(
                                RichText::new(format_message_timestamp(&msg.timestamp))
                                    .size(11.0)
                                    .color(theme.text_muted),
                            );

                            if msg.deleted_locally {
                                pill_badge(
                                    ui,
                                    "DELETED",
                                    Color32::from_rgb(0x3B, 0x1A, 0x1D),
                                    theme.red,
                                );
                            } else if msg.edited_timestamp.is_some() {
                                ui.label(
                                    RichText::new("(edited)")
                                        .size(10.5)
                                        .color(theme.text_muted),
                                );
                            }
                        });
                    }

                    // Markdown text body
                    if !msg.content.is_empty() {
                        let empty_channels: &[DiscordChannel] = &[];
                        let empty_roles: HashMap<String, DiscordRole> = HashMap::new();
                        let md_ctx = MarkdownContext {
                            users: &state.users,
                            channels: state
                                .current_guild()
                                .map(|g| g.channels.as_slice())
                                .unwrap_or(empty_channels),
                            roles: state
                                .current_guild()
                                .map(|g| &g.roles)
                                .unwrap_or(&empty_roles),
                            theme: &theme,
                            clear_urls: config.is_plugin_enabled("clear_urls"),
                            deleted: msg.deleted_locally,
                        };
                        if let Some(clk) =
                            render_markdown(ui, &msg.content, &md_ctx, images, rt, on_image)
                        {
                            match clk {
                                MarkdownClick::OpenUrl(u) => actions.push(UiAction::OpenUrl(u)),
                                MarkdownClick::OpenUserProfile(uid) => {
                                    actions.push(UiAction::OpenUserProfile {
                                        user_id: uid,
                                        guild_id: state.selected_guild_id.clone(),
                                    });
                                }
                                MarkdownClick::JumpChannel(cid) => {
                                    state.selected_channel_id = Some(cid.clone());
                                    state.scroll_to_bottom = true;
                                    actions.push(UiAction::SelectChannel {
                                        guild_id: state.selected_guild_id.clone(),
                                        channel_id: cid,
                                    });
                                }
                            }
                        }
                    }

                    // Attachments (images rendered crisp inline, files as sleek download cards)
                    for att in &msg.attachments {
                        if att.is_image() {
                            if let Some(tex) = images
                                .get_or_request(
                                    &att.url,
                                    ImageKind::Attachment,
                                    rt,
                                    on_image.clone(),
                                )
                                .cloned()
                            {
                                let sz = tex.size_vec2();
                                let max_w = (ui.available_width() - 24.0).clamp(160.0, 420.0);
                                let scale = (max_w / sz.x.max(1.0)).min(280.0 / sz.y.max(1.0)).min(1.0);
                                let disp = sz * scale;
                                let (ir, iresp) = ui.allocate_exact_size(disp, Sense::click());
                                ui.painter().image(
                                    tex.id(),
                                    ir,
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                if iresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    state.lightbox_image_url = Some(att.url.clone());
                                }
                            } else {
                                ui.label(
                                    RichText::new(format!("Loading image: {}", att.filename))
                                        .size(11.5)
                                        .color(theme.text_muted),
                                );
                            }
                        } else if att.is_video() {
                            Frame::new()
                                .fill(theme.bg_secondary)
                                .corner_radius(CornerRadius::same(8))
                                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("▶").size(16.0).color(theme.text_link));
                                        ui.label(
                                            RichText::new(&att.filename)
                                                .strong()
                                                .size(12.5)
                                                .color(theme.text_header),
                                        );
                                        if secondary_button(ui, "Watch video", &theme).clicked() {
                                            actions.push(UiAction::OpenUrl(
                                                if att.proxy_url.is_empty() { att.url.clone() } else { att.proxy_url.clone() },
                                            ));
                                        }
                                    });
                                });
                        } else {
                            Frame::new()
                                .fill(theme.bg_secondary)
                                .corner_radius(CornerRadius::same(8))
                                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let (ir, _) = ui.allocate_exact_size(
                                            vec2(16.0, 16.0),
                                            Sense::hover(),
                                        );
                                        paint_icon(
                                            ui.painter(),
                                            ir,
                                            VectorIcon::Paperclip,
                                            theme.text_link,
                                        );
                                        if ui
                                            .link(
                                                RichText::new(&att.filename)
                                                    .strong()
                                                    .size(12.5)
                                                    .color(theme.text_link),
                                            )
                                            .clicked()
                                        {
                                            actions.push(UiAction::OpenUrl(att.url.clone()));
                                        }
                                        ui.label(
                                            RichText::new(format!("({} KB)", att.size / 1024))
                                                .size(11.0)
                                                .color(theme.text_muted),
                                        );
                                    });
                                });
                        }
                    }

                    // Rich Embeds (authentic Discord colored left accent stripe, thumbnails,
                    // inline field columns, full images, markdown descriptions & footers)
                    for emb in &msg.embeds {
                        render_discord_embed(
                            ui,
                            emb,
                            state,
                            config,
                            images,
                            rt,
                            on_image,
                            actions,
                        );
                    }

                    // Discord Components V1 & V2 (Containers, Sections, TextDisplays,
                    // MediaGalleries, Thumbnails, Files, Separators, ActionRows, Buttons, Selects)
                    if !msg.components.is_empty() {
                        ui.add_space(2.0);
                        for (c_idx, comp) in msg.components.iter().enumerate() {
                            let scope_key = format!("{}_{c_idx}", msg.id);
                            render_message_component(
                                ui,
                                comp,
                                &scope_key,
                                &msg.attachments,
                                state,
                                config,
                                images,
                                rt,
                                on_image,
                                actions,
                            );
                        }
                    }

                    // Interactive reaction pills
                    if !msg.reactions.is_empty() {
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                            for rx in &msg.reactions {
                                let bg = if rx.me {
                                    theme.mention_bg
                                } else {
                                    theme.bg_secondary
                                };
                                let border = if rx.me {
                                    theme.accent
                                } else {
                                    theme.border_subtle
                                };
                                let text = format!("{} {}", rx.emoji_name, rx.count);
                                if styled_button_sized(
                                    ui,
                                    &text,
                                    vec2((text.len() as f32 * 7.2 + 16.0).max(40.0), 24.0),
                                    bg,
                                    theme.bg_modifier_hover,
                                    if rx.me {
                                        theme.mention_fg
                                    } else {
                                        theme.text_normal
                                    },
                                    Some(border),
                                    12.0,
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::ToggleReaction {
                                        channel_id: msg.channel_id.clone(),
                                        message_id: msg.id.clone(),
                                        emoji_key: rx.api_key(),
                                        add: !rx.me,
                                    });
                                }
                            }
                        });
                    }
                });
            });
        })
        .response;

    // Keep the action bar alive as the pointer moves from the message onto the toolbar.
    // Previously visibility depended only on the message rect, so entering Reply made the
    // bar disappear before the click could register (a hover flicker/unclickable button).
    let button_count = if is_mine { 4.0 } else { 2.0 };
    let bar_w = button_count * 34.0 + (button_count - 1.0) * 3.0 + 12.0;
    let bar_pos = pos2(
        (row_resp.rect.max.x - bar_w - 14.0).max(row_resp.rect.min.x + 60.0),
        (row_resp.rect.min.y - 42.0).max(ui.ctx().screen_rect().top()),
    );
    let action_bar_rect = Rect::from_min_size(bar_pos, vec2(bar_w, 40.0));
    let pointer_pos = ui.ctx().pointer_interact_pos();
    let hovered = pointer_pos.is_some_and(|p| {
        row_resp.rect.contains(p) || action_bar_rect.contains(p)
    });
    if hovered {
        state.hovered_message = Some((
            msg.channel_id.clone(),
            msg.id.clone(),
            msg.author.display_name().to_string(),
        ));
        // Left mention stripe or subtle tint overlay
        if msg.mentions_me {
            let bar = Rect::from_min_size(row_resp.rect.min, vec2(3.0, row_resp.rect.height()));
            ui.painter().rect_filled(bar, CornerRadius::ZERO, theme.yellow);
        }

        Area::new(Id::new(("bc_msg_actions", &msg.id)))
            .order(Order::Foreground)
            .fixed_pos(bar_pos)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(theme.bg_floating)
                    .corner_radius(CornerRadius::same(6))
                    .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                    .inner_margin(Margin::symmetric(4, 2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            if icon_button(
                                ui,
                                VectorIcon::Reply,
                                34.0,
                                false,
                                "Reply",
                                &theme,
                            )
                            .clicked()
                            {
                                state.replying_to = Some((
                                    msg.id.clone(),
                                    msg.author.display_name().to_string(),
                                ));
                            }
                            if icon_button(
                                ui,
                                VectorIcon::Copy,
                                34.0,
                                false,
                                "Copy message text",
                                &theme,
                            )
                            .clicked()
                            {
                                actions.push(UiAction::CopyText(msg.content.clone()));
                            }
                            if is_mine {
                                if icon_button(
                                    ui,
                                    VectorIcon::Edit,
                                    34.0,
                                    false,
                                    "Edit message",
                                    &theme,
                                )
                                .clicked()
                                {
                                    state.editing_msg =
                                        Some((msg.id.clone(), msg.content.clone()));
                                    state.composer_text = msg.content.clone();
                                }
                                if icon_button(
                                    ui,
                                    VectorIcon::Trash,
                                    34.0,
                                    false,
                                    "Delete message",
                                    &theme,
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::DeleteMessage {
                                        channel_id: msg.channel_id.clone(),
                                        message_id: msg.id.clone(),
                                    });
                                }
                            }
                        });
                    });
            });
    } else if state.hovered_message.as_ref().is_some_and(|(_, id, _)| id == &msg.id) {
        state.hovered_message = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_markdown_with_actions<F>(
    ui: &mut Ui,
    content: &str,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    if content.is_empty() {
        return;
    }
    let theme = state.theme.clone();
    let empty_channels: &[DiscordChannel] = &[];
    let empty_roles: HashMap<String, DiscordRole> = HashMap::new();
    let md_ctx = MarkdownContext {
        users: &state.users,
        channels: state
            .current_guild()
            .map(|g| g.channels.as_slice())
            .unwrap_or(empty_channels),
        roles: state
            .current_guild()
            .map(|g| &g.roles)
            .unwrap_or(&empty_roles),
        theme: &theme,
        clear_urls: config.is_plugin_enabled("clear_urls"),
        deleted: false,
    };
    if let Some(clk) = render_markdown(ui, content, &md_ctx, images, rt, on_image) {
        match clk {
            MarkdownClick::OpenUrl(u) => actions.push(UiAction::OpenUrl(u)),
            MarkdownClick::OpenUserProfile(uid) => {
                actions.push(UiAction::OpenUserProfile {
                    user_id: uid,
                    guild_id: state.selected_guild_id.clone(),
                });
            }
            MarkdownClick::JumpChannel(cid) => {
                state.selected_channel_id = Some(cid.clone());
                state.scroll_to_bottom = true;
                actions.push(UiAction::SelectChannel {
                    guild_id: state.selected_guild_id.clone(),
                    channel_id: cid,
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_discord_embed<F>(
    ui: &mut Ui,
    emb: &DiscordEmbed,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    let accent = emb
        .color
        .filter(|&c| c != 0)
        .map(rgb_from_u32)
        .unwrap_or(theme.accent);
    let max_w = (ui.available_width() - 24.0).clamp(240.0, 520.0);

    let emb_resp = Frame::new()
        .fill(theme.bg_secondary)
        .corner_radius(CornerRadius::same(6))
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .inner_margin(Margin {
            left: 14,
            right: 12,
            top: 10,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_max_width(max_w);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;

                // Top header + content alongside optional right-aligned Thumbnail
                ui.horizontal_top(|ui| {
                    let has_thumb = emb.thumbnail_url.is_some();
                    let body_w = if has_thumb {
                        (max_w - 102.0).max(150.0)
                    } else {
                        max_w - 8.0
                    };

                    ui.allocate_ui_with_layout(
                        vec2(body_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            if let Some(prov) = &emb.provider_name {
                                ui.label(
                                    RichText::new(prov).size(11.0).color(theme.text_muted),
                                );
                            }
                            if let Some(a) = &emb.author_name {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if let Some(a_icon) = &emb.author_icon_url {
                                        if let Some(tex) = images
                                            .get_or_request(
                                                a_icon,
                                                ImageKind::Avatar,
                                                rt,
                                                on_image.clone(),
                                            )
                                            .cloned()
                                        {
                                            let (ir, _) = ui.allocate_exact_size(
                                                vec2(18.0, 18.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().image(
                                                tex.id(),
                                                ir,
                                                Rect::from_min_max(
                                                    pos2(0.0, 0.0),
                                                    pos2(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                        }
                                    }
                                    let a_resp = ui.label(
                                        RichText::new(a)
                                            .strong()
                                            .size(12.0)
                                            .color(theme.text_header),
                                    );
                                    if let Some(au) = &emb.author_url {
                                        if a_resp
                                            .interact(Sense::click())
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            actions.push(UiAction::OpenUrl(au.clone()));
                                        }
                                    }
                                });
                            }
                            if let Some(t) = &emb.title {
                                let resp = ui.label(
                                    RichText::new(t).strong().size(14.0).color(
                                        if emb.url.is_some() {
                                            theme.text_link
                                        } else {
                                            theme.text_header
                                        },
                                    ),
                                );
                                if let Some(u) = &emb.url {
                                    if resp
                                        .interact(Sense::click())
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        actions.push(UiAction::OpenUrl(u.clone()));
                                    }
                                }
                            }
                            if let Some(d) = &emb.description {
                                render_markdown_with_actions(
                                    ui, d, state, config, images, rt, on_image, actions,
                                );
                            }
                            if let Some(video_url) = emb.url.as_deref().filter(|u| is_youtube_url(u)) {
                                ui.add_space(4.0);
                                if secondary_button(ui, "▶  Watch on YouTube", &theme).clicked() {
                                    actions.push(UiAction::OpenUrl(video_url.to_string()));
                                }
                            }
                        },
                    );

                    if let Some(thumb_url) = &emb.thumbnail_url {
                        ui.add_space(8.0);
                        render_thumbnail_image(
                            ui,
                            state,
                            thumb_url,
                            80.0,
                            None,
                            images,
                            rt,
                            on_image,
                            &theme,
                        );
                    }
                });

                // Embed Fields (real inline multi-column rows up to 3 columns wide!)
                if !emb.fields.is_empty() {
                    ui.add_space(4.0);
                    let mut idx = 0;
                    while idx < emb.fields.len() {
                        if emb.fields[idx].inline {
                            let start = idx;
                            while idx < emb.fields.len()
                                && emb.fields[idx].inline
                                && (idx - start) < 3
                            {
                                idx += 1;
                            }
                            let row_fields = &emb.fields[start..idx];
                            let col_w = ((max_w - 28.0) / row_fields.len() as f32).max(90.0);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                for f in row_fields {
                                    ui.allocate_ui_with_layout(
                                        vec2(col_w, 0.0),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            ui.label(
                                                RichText::new(&f.name)
                                                    .strong()
                                                    .size(12.0)
                                                    .color(theme.text_header),
                                            );
                                            render_markdown_with_actions(
                                                ui, &f.value, state, config, images, rt, on_image,
                                                actions,
                                            );
                                        },
                                    );
                                }
                            });
                            ui.add_space(3.0);
                        } else {
                            let f = &emb.fields[idx];
                            ui.label(
                                RichText::new(&f.name)
                                    .strong()
                                    .size(12.0)
                                    .color(theme.text_header),
                            );
                            render_markdown_with_actions(
                                ui, &f.value, state, config, images, rt, on_image, actions,
                            );
                            ui.add_space(3.0);
                            idx += 1;
                        }
                    }
                }

                // Full-width Embed Image
                if let Some(img_url) = &emb.image_url {
                    ui.add_space(4.0);
                    if let Some(tex) = images
                        .get_or_request(img_url, ImageKind::Attachment, rt, on_image.clone())
                        .cloned()
                    {
                        let sz = tex.size_vec2();
                        let img_max_w = (max_w - 16.0).clamp(160.0, 460.0);
                        let scale =
                            (img_max_w / sz.x.max(1.0)).min(280.0 / sz.y.max(1.0)).min(1.0);
                        let disp = sz * scale;
                        let (ir, iresp) = ui.allocate_exact_size(disp, Sense::click());
                        ui.painter().image(
                            tex.id(),
                            ir,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        if iresp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            state.lightbox_image_url = Some(img_url.clone());
                        }
                    }
                }

                // Footer + Timestamp
                if emb.footer_text.is_some() || emb.timestamp.is_some() {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if let Some(fi) = &emb.footer_icon_url {
                            if let Some(tex) = images
                                .get_or_request(fi, ImageKind::Avatar, rt, on_image.clone())
                                .cloned()
                            {
                                let (ir, _) =
                                    ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                                ui.painter().image(
                                    tex.id(),
                                    ir,
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                        }
                        let mut footer_line = emb.footer_text.clone().unwrap_or_default();
                        if let Some(ts) = &emb.timestamp {
                            let formatted = format_message_timestamp(ts);
                            if !footer_line.is_empty() {
                                footer_line.push_str("  •  ");
                            }
                            footer_line.push_str(&formatted);
                        }
                        ui.label(
                            RichText::new(footer_line)
                                .size(11.0)
                                .color(theme.text_muted),
                        );
                    });
                }
            });
        });

    let stripe = Rect::from_min_size(
        emb_resp.response.rect.min,
        vec2(4.0, emb_resp.response.rect.height()),
    );
    ui.painter().rect_filled(
        stripe,
        CornerRadius {
            nw: 6,
            sw: 6,
            ne: 0,
            se: 0,
        },
        accent,
    );
    ui.add_space(3.0);
}

#[allow(clippy::too_many_arguments)]
fn render_thumbnail_image<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    url: &str,
    size: f32,
    alt: Option<&str>,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    theme: &BuffCordTheme,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    if url.is_empty() {
        return;
    }
    if let Some(tex) = images
        .get_or_request(url, ImageKind::Attachment, rt, on_image.clone())
        .cloned()
    {
        let (ir, iresp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
        ui.painter()
            .rect_filled(ir, CornerRadius::same(8), theme.bg_tertiary);
        ui.painter().image(
            tex.id(),
            ir,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let iresp = iresp.on_hover_cursor(CursorIcon::PointingHand);
        let iresp = if let Some(desc) = alt {
            iresp.on_hover_text(desc)
        } else {
            iresp
        };
        if iresp.clicked() {
            state.lightbox_image_url = Some(url.to_string());
        }
    } else {
        let (ir, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
        ui.painter()
            .rect_filled(ir, CornerRadius::same(8), theme.bg_tertiary);
        ui.painter().text(
            ir.center(),
            Align2::CENTER_CENTER,
            "...",
            FontId::proportional(11.0),
            theme.text_muted,
        );
    }
}

fn is_youtube_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !matches!(scheme, "http" | "https") {
        return false;
    }
    let host = rest
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or_default()
        .trim_start_matches("www.")
        .to_ascii_lowercase();
    matches!(
        host.as_str(),
        "youtube.com" | "m.youtube.com" | "youtu.be" | "youtube-nocookie.com"
    )
}

fn resolve_component_media_url(raw_url: &str, attachments: &[DiscordAttachment]) -> String {
    if let Some(fname) = raw_url.strip_prefix("attachment://") {
        if let Some(att) = attachments.iter().find(|a| a.filename == fname) {
            if !att.proxy_url.is_empty() {
                return att.proxy_url.clone();
            }
            return att.url.clone();
        }
    }
    raw_url.to_string()
}

fn format_file_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

#[allow(clippy::too_many_arguments)]
fn render_message_component<F>(
    ui: &mut Ui,
    comp: &MessageComponent,
    scope_key: &str,
    attachments: &[DiscordAttachment],
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    let max_w = (ui.available_width() - 16.0).clamp(220.0, 560.0);

    match comp {
        MessageComponent::Container {
            components,
            accent_color,
            spoiler,
        } => {
            let revealed = !*spoiler || state.revealed_spoilers.contains(scope_key);
            if !revealed {
                if secondary_button(ui, "Spoiler container — click to reveal", &theme).clicked() {
                    state.revealed_spoilers.insert(scope_key.to_string());
                }
                ui.add_space(4.0);
                return;
            }
            let left_pad = if accent_color.is_some() { 14 } else { 12 };
            let card_resp = Frame::new()
                .fill(Color32::from_rgb(0x20, 0x22, 0x2A))
                .corner_radius(CornerRadius::same(8))
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .inner_margin(Margin {
                    left: left_pad,
                    right: 12,
                    top: 10,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    ui.set_max_width(max_w);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        for (idx, child) in components.iter().enumerate() {
                            let child_key = format!("{scope_key}_c{idx}");
                            render_message_component(
                                ui,
                                child,
                                &child_key,
                                attachments,
                                state,
                                config,
                                images,
                                rt,
                                on_image,
                                actions,
                            );
                        }
                    });
                });
            if let Some(col_u32) = accent_color {
                let stripe = Rect::from_min_size(
                    card_resp.response.rect.min,
                    vec2(4.0, card_resp.response.rect.height()),
                );
                ui.painter().rect_filled(
                    stripe,
                    CornerRadius {
                        nw: 8,
                        sw: 8,
                        ne: 0,
                        se: 0,
                    },
                    rgb_from_u32(*col_u32),
                );
            }
            ui.add_space(4.0);
        }

        MessageComponent::Section {
            components,
            accessory,
        } => {
            let has_acc = accessory.is_some();
            let acc_w = match accessory.as_deref() {
                Some(MessageComponent::Thumbnail { .. }) => 92.0,
                Some(MessageComponent::Button { .. }) => 126.0,
                _ => 0.0,
            };
            let text_w = if has_acc {
                (max_w - acc_w - 10.0).max(140.0)
            } else {
                max_w
            };
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.allocate_ui_with_layout(
                    vec2(text_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for (idx, child) in components.iter().enumerate() {
                            let child_key = format!("{scope_key}_s{idx}");
                            render_message_component(
                                ui,
                                child,
                                &child_key,
                                attachments,
                                state,
                                config,
                                images,
                                rt,
                                on_image,
                                actions,
                            );
                        }
                    },
                );
                if let Some(acc) = accessory {
                    let acc_key = format!("{scope_key}_acc");
                    render_message_component(
                        ui,
                        acc,
                        &acc_key,
                        attachments,
                        state,
                        config,
                        images,
                        rt,
                        on_image,
                        actions,
                    );
                }
            });
        }

        MessageComponent::TextDisplay { content } => {
            render_markdown_with_actions(
                ui, content, state, config, images, rt, on_image, actions,
            );
        }

        MessageComponent::Thumbnail {
            media,
            description,
            spoiler,
        } => {
            let revealed = !*spoiler || state.revealed_spoilers.contains(scope_key);
            if !revealed {
                let (r, resp) = ui.allocate_exact_size(vec2(80.0, 80.0), Sense::click());
                ui.painter()
                    .rect_filled(r, CornerRadius::same(8), theme.bg_tertiary);
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    "SPOILER",
                    FontId::proportional(10.0),
                    theme.text_header,
                );
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    state.revealed_spoilers.insert(scope_key.to_string());
                }
            } else {
                let url = resolve_component_media_url(media.best_url(), attachments);
                render_thumbnail_image(
                    ui,
                    state,
                    &url,
                    80.0,
                    description.as_deref(),
                    images,
                    rt,
                    on_image,
                    &theme,
                );
            }
        }

        MessageComponent::MediaGallery { items } => {
            if items.is_empty() {
                return;
            }
            let cols = match items.len() {
                1 => 1usize,
                2 | 4 => 2usize,
                _ => 3usize,
            };
            let cell_w = ((max_w - (cols.saturating_sub(1) as f32) * 6.0) / cols as f32)
                .clamp(110.0, if cols == 1 { 420.0 } else { 220.0 });

            for (row_idx, row_items) in items.chunks(cols).enumerate() {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (col_idx, item) in row_items.iter().enumerate() {
                        let item_key = format!("{scope_key}_g{row_idx}_{col_idx}");
                        let revealed =
                            !item.spoiler || state.revealed_spoilers.contains(&item_key);
                        let url = resolve_component_media_url(item.media.best_url(), attachments);

                        if !revealed {
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(cell_w, 120.0), Sense::click());
                            ui.painter()
                                .rect_filled(r, CornerRadius::same(8), theme.bg_tertiary);
                            ui.painter().text(
                                r.center(),
                                Align2::CENTER_CENTER,
                                "SPOILER — click to view",
                                FontId::proportional(11.0),
                                theme.text_header,
                            );
                            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                state.revealed_spoilers.insert(item_key);
                            }
                        } else if let Some(tex) = images
                            .get_or_request(&url, ImageKind::Attachment, rt, on_image.clone())
                            .cloned()
                        {
                            let sz = tex.size_vec2();
                            let max_h = if cols == 1 { 280.0 } else { 170.0 };
                            let scale =
                                (cell_w / sz.x.max(1.0)).min(max_h / sz.y.max(1.0)).min(1.0);
                            let disp = sz * scale;
                            let (ir, iresp) = ui.allocate_exact_size(disp, Sense::click());
                            ui.painter().image(
                                tex.id(),
                                ir,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            let iresp = iresp.on_hover_cursor(CursorIcon::PointingHand);
                            let iresp = if let Some(desc) = &item.description {
                                iresp.on_hover_text(desc)
                            } else {
                                iresp
                            };
                            if iresp.clicked() {
                                actions.push(UiAction::OpenUrl(url));
                            }
                        } else {
                            let (r, _) =
                                ui.allocate_exact_size(vec2(cell_w, 96.0), Sense::hover());
                            ui.painter()
                                .rect_filled(r, CornerRadius::same(8), theme.bg_tertiary);
                            ui.painter().text(
                                r.center(),
                                Align2::CENTER_CENTER,
                                "Loading media...",
                                FontId::proportional(11.0),
                                theme.text_muted,
                            );
                        }
                    }
                });
                ui.add_space(4.0);
            }
        }

        MessageComponent::File {
            file,
            name,
            size,
            spoiler,
        } => {
            let revealed = !*spoiler || state.revealed_spoilers.contains(scope_key);
            if !revealed {
                if secondary_button(ui, "Spoiler file — click to reveal", &theme).clicked() {
                    state.revealed_spoilers.insert(scope_key.to_string());
                }
                return;
            }
            let url = resolve_component_media_url(file.best_url(), attachments);
            let display_name = name.clone().unwrap_or_else(|| {
                file.url
                    .rsplit('/')
                    .next()
                    .unwrap_or("attachment")
                    .to_string()
            });
            Frame::new()
                .fill(theme.bg_secondary)
                .corner_radius(CornerRadius::same(8))
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        paint_icon(ui.painter(), ir, VectorIcon::Paperclip, theme.text_link);
                        if ui
                            .link(
                                RichText::new(&display_name)
                                    .strong()
                                    .size(12.5)
                                    .color(theme.text_link),
                            )
                            .clicked()
                            && !url.is_empty()
                        {
                            actions.push(UiAction::OpenUrl(url));
                        }
                        if let Some(sz) = size {
                            ui.label(
                                RichText::new(format!("({})", format_file_size(*sz)))
                                    .size(11.0)
                                    .color(theme.text_muted),
                            );
                        }
                    });
                });
        }

        MessageComponent::Separator { divider, spacing } => {
            let pad = if *spacing >= 2 { 10.0 } else { 4.0 };
            ui.add_space(pad);
            if *divider {
                hairline_h(ui, theme.border_subtle);
            }
            ui.add_space(pad);
        }

        MessageComponent::ActionRow { components } => {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (idx, child) in components.iter().enumerate() {
                    let child_key = format!("{scope_key}_r{idx}");
                    render_message_component(
                        ui,
                        child,
                        &child_key,
                        attachments,
                        state,
                        config,
                        images,
                        rt,
                        on_image,
                        actions,
                    );
                }
            });
        }

        MessageComponent::Button {
            style,
            label,
            emoji_name,
            url,
            disabled,
        } => {
            let mut text = String::new();
            if let Some(em) = emoji_name {
                text.push_str(em);
                if label.is_some() {
                    text.push(' ');
                }
            }
            if let Some(lbl) = label {
                text.push_str(lbl);
            }
            if text.is_empty() {
                text.push_str("Button");
            }
            if *style == 5 {
                text.push_str(" ↗");
            }

            let (base_bg, hover_bg, fg) = match style {
                1 | 6 => (theme.accent, theme.accent_hover, Color32::WHITE),
                3 => (theme.green, Color32::from_rgb(0x1E, 0x7A, 0x45), Color32::WHITE),
                4 => (theme.red, Color32::from_rgb(0xBA, 0x2F, 0x33), Color32::WHITE),
                _ => (
                    Color32::from_rgb(0x36, 0x38, 0x44),
                    Color32::from_rgb(0x45, 0x48, 0x56),
                    theme.text_header,
                ),
            };
            let bg = if *disabled {
                Color32::from_rgba_unmultiplied(base_bg.r(), base_bg.g(), base_bg.b(), 110)
            } else {
                base_bg
            };
            let w = (text.chars().count() as f32 * 7.6 + 24.0).clamp(64.0, 260.0);
            let resp = styled_button_sized(
                ui,
                &text,
                vec2(w, 30.0),
                bg,
                if *disabled { bg } else { hover_bg },
                fg,
                None,
                12.5,
            );
            if !*disabled && resp.clicked() {
                if let Some(u) = url {
                    actions.push(UiAction::OpenUrl(u.clone()));
                } else {
                    state.notify_banner("Bot interactive buttons require Discord interaction API");
                }
            }
        }

        MessageComponent::SelectMenu {
            placeholder,
            options,
            disabled,
        } => {
            let default_lbl = options
                .iter()
                .find(|o| o.default)
                .map(|o| o.label.as_str());
            let label = default_lbl
                .or(placeholder.as_deref())
                .unwrap_or("Select an option");
            let suffix = if !options.is_empty() {
                format!(" ({} options)  ▾", options.len())
            } else {
                "  ▾".to_string()
            };
            Frame::new()
                .fill(theme.bg_tertiary)
                .corner_radius(CornerRadius::same(6))
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_min_width(220.0_f32.min(max_w));
                    ui.label(
                        RichText::new(format!("{label}{suffix}"))
                            .size(12.5)
                            .color(if *disabled {
                                theme.text_muted
                            } else {
                                theme.text_normal
                            }),
                    );
                });
        }
    }
}

fn render_composer_dock(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    ch: &DiscordChannel,
    actions: &mut Vec<UiAction>,
) {
    let theme = state.theme.clone();

    // Typing indicator line
    if let Some(typers) = state.typing_users.get(&ch.id) {
        if !typers.is_empty() {
            let names: Vec<&str> = typers.iter().map(|(_, n, _)| n.as_str()).collect();
            let text = match names.len() {
                1 => format!("{} is typing...", names[0]),
                2 => format!("{} and {} are typing...", names[0], names[1]),
                _ => "Several people are typing...".to_string(),
            };
            ui.label(RichText::new(text).size(11.5).color(theme.text_muted));
            ui.add_space(2.0);
        }
    }

    // Reply / Edit / Attachment context pill bar
    if let Some((_, author_name)) = state.replying_to.clone() {
        Frame::new()
            .fill(theme.bg_secondary)
            .corner_radius(CornerRadius {
                nw: 8,
                ne: 8,
                sw: 0,
                se: 0,
            })
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Replying to {author_name}"))
                            .size(12.0)
                            .color(theme.text_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, VectorIcon::Close, 20.0, false, "Cancel reply", &theme)
                            .clicked()
                        {
                            state.replying_to = None;
                        }
                        let ping_lbl = if state.reply_ping { "@ ON" } else { "@ OFF" };
                        let ping_col = if state.reply_ping {
                            theme.accent
                        } else {
                            theme.text_muted
                        };
                        if styled_button_sized(
                            ui,
                            ping_lbl,
                            vec2(52.0, 20.0),
                            theme.bg_tertiary,
                            theme.bg_modifier_hover,
                            ping_col,
                            None,
                            10.5,
                        )
                        .clicked()
                        {
                            state.reply_ping = !state.reply_ping;
                        }
                    });
                });
            });
    } else if state.editing_msg.is_some() {
        Frame::new()
            .fill(theme.bg_secondary)
            .corner_radius(CornerRadius {
                nw: 8,
                ne: 8,
                sw: 0,
                se: 0,
            })
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Editing message — press ESC to cancel")
                            .size(12.0)
                            .color(theme.yellow),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, VectorIcon::Close, 20.0, false, "Cancel edit", &theme)
                            .clicked()
                        {
                            state.editing_msg = None;
                            state.composer_text.clear();
                        }
                    });
                });
            });
    }

    if let Some(att) = state.pending_attachment.clone() {
        let fname = att
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("attachment");
        Frame::new()
            .fill(theme.bg_secondary)
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Attached: {fname}"))
                            .size(12.0)
                            .color(theme.text_header),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, VectorIcon::Close, 18.0, false, "Remove file", &theme)
                            .clicked()
                        {
                            state.pending_attachment = None;
                        }
                    });
                });
            });
        ui.add_space(4.0);
    }

    // Modern rounded Discord composer pill
    Frame::new()
        .fill(theme.bg_composer)
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                if icon_button(
                    ui,
                    VectorIcon::Plus,
                    28.0,
                    false,
                    "Attach a file",
                    &theme,
                )
                .clicked()
                {
                    actions.push(UiAction::PickAttachmentFile);
                }

                let hint = if ch.guild_id.is_some() {
                    format!("Message #{}", ch.name)
                } else {
                    format!("Message {}", ch.display_name())
                };
                let input_w = (ui.available_width() - 82.0).max(120.0);
                let resp = ui.add(
                    TextEdit::singleline(&mut state.composer_text)
                        .frame(false)
                        .desired_width(input_w)
                        .font(FontId::proportional(14.0))
                        .hint_text(RichText::new(hint).size(13.5).color(theme.text_muted)),
                );

                if resp.changed() && !state.composer_text.is_empty() {
                    let should_type = state
                        .last_typing_sent
                        .is_none_or(|t| t.elapsed() > Duration::from_secs(7));
                    if should_type {
                        state.last_typing_sent = Some(Instant::now());
                        actions.push(UiAction::TriggerTyping(ch.id.clone()));
                    }
                }

                let emoji_menu = ui.menu_button("😀", |ui| {
                    ui.set_max_width(236.0);
                    ui.horizontal_wrapped(|ui| {
                        for emoji in [
                            "😀", "😃", "😄", "😁", "😆", "😅", "😂", "🤣", "😊", "😍",
                            "🥰", "😎", "🤔", "😭", "😡", "👍", "👎", "👏", "🙏", "❤️",
                            "🔥", "🎉", "✨", "💯", "💀", "🤝", "👀", "✅",
                        ] {
                            if ui.button(emoji).clicked() {
                                state.composer_text.push_str(emoji);
                                ui.close_menu();
                            }
                        }
                    });
                })
                .response;
                let _ = emoji_menu.on_hover_text("Insert emoji");

                let send_pressed = (resp.lost_focus()
                    && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift))
                    || icon_button(ui, VectorIcon::Send, 28.0, false, "Send message", &theme)
                        .clicked();

                if send_pressed {
                    let text = state.composer_text.trim().to_string();
                    let has_att = state.pending_attachment.is_some();
                    if !text.is_empty() || has_att {
                        if let Some((mid, _)) = state.editing_msg.take() {
                            actions.push(UiAction::EditMessage {
                                channel_id: ch.id.clone(),
                                message_id: mid,
                                content: text,
                            });
                        } else {
                            let reply_to = state.replying_to.take().map(|(id, _)| id);
                            let attachment = state.pending_attachment.take();
                            actions.push(UiAction::SendMessage {
                                channel_id: ch.id.clone(),
                                content: text,
                                reply_to,
                                ping_reply: state.reply_ping,
                                attachment,
                            });
                        }
                        state.composer_text.clear();
                        resp.request_focus();
                    }
                }
            });
        });
}

// ============================================================================
// 6. FRIENDS VIEW & QUESTS VIEW
// ============================================================================

fn render_friends_view<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();

    // Header
    egui::TopBottomPanel::top("bc_friends_header")
        .exact_height(48.0)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme.bg_primary)
                .inner_margin(Margin::symmetric(18, 8)),
        )
        .show_inside(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                paint_icon(ui.painter(), ir, VectorIcon::Users, theme.text_header);
                ui.label(
                    RichText::new("Friends")
                        .strong()
                        .size(15.0)
                        .color(theme.text_header),
                );
                ui.add_space(12.0);
                for (tab, lbl) in [
                    (FriendsFilter::Online, "Online"),
                    (FriendsFilter::All, "All"),
                    (FriendsFilter::Pending, "Pending"),
                    (FriendsFilter::Blocked, "Blocked"),
                ] {
                    let active = state.friends_filter == tab;
                    if styled_button_sized(
                        ui,
                        lbl,
                        vec2(72.0, 26.0),
                        if active {
                            theme.bg_modifier_selected
                        } else {
                            Color32::TRANSPARENT
                        },
                        theme.bg_modifier_hover,
                        if active {
                            theme.text_header
                        } else {
                            theme.text_muted
                        },
                        None,
                        12.5,
                    )
                    .clicked()
                    {
                        state.friends_filter = tab;
                    }
                }
            });
        });

    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(theme.bg_primary)
                .inner_margin(Margin::symmetric(20, 12)),
        )
        .show_inside(ui, |ui| {
            hairline_h(ui, theme.border_subtle);
            ui.add_space(10.0);

            let filtered: Vec<Relationship> = state
                .relationships
                .iter()
                .filter(|r| match state.friends_filter {
                    FriendsFilter::Online => {
                        r.kind == 1
                            && state
                                .presences
                                .get(&r.user.id)
                                .is_some_and(|p| p.status != PresenceStatus::Offline)
                    }
                    FriendsFilter::All => r.kind == 1,
                    FriendsFilter::Pending => r.kind == 3 || r.kind == 4,
                    FriendsFilter::Blocked => r.kind == 2,
                })
                .cloned()
                .collect();

            ui.label(
                RichText::new(format!("{:?} — {}", state.friends_filter, filtered.len())
                    .to_uppercase())
                .strong()
                .size(11.0)
                .color(theme.text_muted),
            );
            ui.add_space(8.0);

            ScrollArea::vertical()
                .id_salt("bc_friends_list")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if filtered.is_empty() {
                        ui.add_space(24.0);
                        ui.label(
                            RichText::new("No users match this filter right now.")
                                .size(13.0)
                                .color(theme.text_muted),
                        );
                        return;
                    }

                    for rel in filtered {
                        let st = state
                            .presences
                            .get(&rel.user.id)
                            .map(|p| p.status)
                            .unwrap_or(PresenceStatus::Offline);
                        let expected_card = Rect::from_min_size(
                            ui.cursor().min,
                            vec2(ui.available_width(), 76.0),
                        );
                        let av_tex = rel.user.avatar_url(64).and_then(|url| {
                            visible_image_texture(
                                ui, images, &url, ImageKind::Avatar, expected_card, rt, on_image,
                            )
                        });
                        let card_response = ui.interact(
                            expected_card,
                            Id::new(("bc_friend_card", rel.user.id.as_str())),
                            Sense::click(),
                        );

                        Frame::new()
                            .fill(theme.bg_secondary)
                            .corner_radius(CornerRadius::same(8))
                            .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if paint_avatar(
                                        ui,
                                        34.0,
                                        av_tex.as_ref(),
                                        &rel.user.id,
                                        &rel.user.initial(),
                                        Some((st, theme.bg_secondary)),
                                        &theme,
                                    )
                                    .clicked()
                                    {
                                        actions.push(UiAction::OpenUserProfile {
                                            user_id: rel.user.id.clone(),
                                            guild_id: None,
                                        });
                                    }
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.label(
                                            RichText::new(rel.user.display_name())
                                                .strong()
                                                .size(13.5)
                                                .color(theme.text_header),
                                        );
                                        let st_label = match rel.kind {
                                            3 => "Incoming Friend Request",
                                            4 => "Outgoing Friend Request",
                                            2 => "Blocked",
                                            _ => match st {
                                                PresenceStatus::Online => "Online",
                                                PresenceStatus::Idle => "Idle",
                                                PresenceStatus::Dnd => "Do Not Disturb",
                                                PresenceStatus::Offline => "Offline",
                                            },
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "@{} — {st_label}",
                                                rel.user.username
                                            ))
                                            .size(11.5)
                                            .color(theme.text_muted),
                                        );
                                    });

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if rel.kind == 3 {
                                            if danger_button(ui, "Ignore", &theme).clicked() {
                                                actions.push(UiAction::RemoveRelationship(
                                                    rel.user.id.clone(),
                                                ));
                                            }
                                            if success_button(ui, "Accept", &theme).clicked() {
                                                actions.push(UiAction::AcceptFriend(
                                                    rel.user.id.clone(),
                                                ));
                                            }
                                        } else if rel.kind == 1 {
                                            if secondary_button(ui, "Message", &theme).clicked() {
                                                actions.push(UiAction::OpenDmWithUser(
                                                    rel.user.id.clone(),
                                                ));
                                            }
                                        } else if secondary_button(ui, "Remove", &theme).clicked() {
                                            actions.push(UiAction::RemoveRelationship(
                                                rel.user.id.clone(),
                                            ));
                                        }
                                    });
                                });
                            });
                        if card_response.clicked() && rel.kind == 1 {
                            actions.push(UiAction::OpenDmWithUser(rel.user.id.clone()));
                        }
                        ui.add_space(6.0);
                    }
                });
        });
}

fn render_quests_view(ui: &mut Ui, state: &mut BuffCordUiState, actions: &mut Vec<UiAction>) {
    let theme = state.theme.clone();

    egui::TopBottomPanel::top("bc_quests_header")
        .exact_height(48.0)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme.bg_primary)
                .inner_margin(Margin::symmetric(18, 8)),
        )
        .show_inside(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                paint_icon(ui.painter(), ir, VectorIcon::Quest, theme.accent);
                ui.label(
                    RichText::new("Discord Quests")
                        .strong()
                        .size(15.0)
                        .color(theme.text_header),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if secondary_button(ui, "Refresh Quests", &theme).clicked() {
                        state.quests_loading = true;
                        actions.push(UiAction::LoadQuests);
                    }
                });
            });
        });

    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(theme.bg_primary)
                .inner_margin(Margin::symmetric(20, 12)),
        )
        .show_inside(ui, |ui| {
            hairline_h(ui, theme.border_subtle);
            ui.add_space(12.0);

            if state.quests_loading {
                ui.label(
                    RichText::new("Loading active Discord Quests...")
                        .size(13.0)
                        .color(theme.text_muted),
                );
                return;
            }
            if let Some(err) = &state.quests_error {
                ui.label(RichText::new(err).size(13.0).color(theme.red));
                return;
            }
            if state.quests.is_empty() {
                ui.label(
                    RichText::new("No active Quests returned for your account right now.")
                        .size(13.0)
                        .color(theme.text_muted),
                );
                return;
            }

            ScrollArea::vertical()
                .id_salt("bc_quests_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for q in &state.quests {
                        Frame::new()
                            .fill(theme.bg_secondary)
                            .corner_radius(CornerRadius::same(10))
                            .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                            .inner_margin(Margin::same(16))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&q.title)
                                                .strong()
                                                .size(14.5)
                                                .color(theme.text_header),
                                        );
                                        if q.completed {
                                            pill_badge(ui, "COMPLETED", theme.green, Color32::WHITE);
                                        } else if q.enrolled {
                                            pill_badge(ui, "ENROLLED", theme.accent, Color32::WHITE);
                                        }
                                    });
                                    ui.label(
                                        RichText::new(format!(
                                            "Game: {}  |  Reward: {}",
                                            q.game_title, q.reward_name
                                        ))
                                        .size(12.0)
                                        .color(theme.text_muted),
                                    );
                                    ui.add_space(8.0);
                                    let bar_w = ui.available_width().min(360.0);
                                    let (br, _) =
                                        ui.allocate_exact_size(vec2(bar_w, 8.0), Sense::hover());
                                    ui.painter().rect_filled(
                                        br,
                                        CornerRadius::same(4),
                                        theme.bg_tertiary,
                                    );
                                    let fill_w = bar_w * (q.progress_pct.clamp(0.0, 100.0) / 100.0);
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(br.min, vec2(fill_w, 8.0)),
                                        CornerRadius::same(4),
                                        theme.accent,
                                    );
                                });
                            });
                        ui.add_space(8.0);
                    }
                });
        });
}

// ============================================================================
// 7. FULL-WINDOW DISCORD-STYLE SETTINGS VIEW (ZERO HORIZONTAL SPRAWL!)
// ============================================================================

fn render_settings_view(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    config: &mut BuffCordConfig,
    accounts: &AccountStore,
    actions: &mut Vec<UiAction>,
    factory_chord: bool,
) {
    let theme = state.theme.clone();

    // Left Settings Navigation Sidebar (232px)
    egui::SidePanel::left("bc_settings_nav")
        .exact_width(232.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme.bg_secondary)
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .inner_margin(Margin::symmetric(14, 18)),
        )
        .show(ctx, |ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                    ui.painter()
                        .rect_filled(ir, CornerRadius::same(5), theme.accent);
                    paint_icon(
                        ui.painter(),
                        ir.shrink(4.0),
                        VectorIcon::Lightning,
                        Color32::WHITE,
                    );
                    ui.label(
                        RichText::new("BuffCord Settings")
                            .strong()
                            .size(14.5)
                            .color(theme.text_header),
                    );
                });

                ui.add_space(16.0);
                settings_section_header(ui, "BUFFCORD", &theme);
                let enabled_plugins = BUILTIN_PLUGINS
                    .iter()
                    .filter(|p| config.is_plugin_enabled(p.id))
                    .count();
                settings_nav_item(
                    ui,
                    "Plugins",
                    Some(format!("{enabled_plugins}/{}", BUILTIN_PLUGINS.len())),
                    state.settings_tab == SettingsTab::Plugins,
                    &theme,
                    || state.settings_tab = SettingsTab::Plugins,
                );
                settings_nav_item(
                    ui,
                    "Game Mode & RAM",
                    None,
                    state.settings_tab == SettingsTab::GameMode,
                    &theme,
                    || state.settings_tab = SettingsTab::GameMode,
                );
                settings_nav_item(
                    ui,
                    "QuickCSS Themes",
                    None,
                    state.settings_tab == SettingsTab::QuickCss,
                    &theme,
                    || state.settings_tab = SettingsTab::QuickCss,
                );

                ui.add_space(14.0);
                hairline_h(ui, theme.border_subtle);
                ui.add_space(12.0);
                settings_section_header(ui, "USER SETTINGS", &theme);
                settings_nav_item(
                    ui,
                    "My Profile",
                    None,
                    state.settings_tab == SettingsTab::EditProfile,
                    &theme,
                    || state.settings_tab = SettingsTab::EditProfile,
                );
                settings_nav_item(
                    ui,
                    "Accounts",
                    Some(accounts.accounts.len().to_string()),
                    state.settings_tab == SettingsTab::Accounts,
                    &theme,
                    || state.settings_tab = SettingsTab::Accounts,
                );

                ui.add_space(14.0);
                hairline_h(ui, theme.border_subtle);
                ui.add_space(12.0);
                settings_section_header(ui, "APPLICATION", &theme);
                settings_nav_item(
                    ui,
                    "About BuffCord",
                    None,
                    state.settings_tab == SettingsTab::About,
                    &theme,
                    || state.settings_tab = SettingsTab::About,
                );

                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.label(
                        RichText::new(format!("BuffCord v{} | Pure Rust", state.version))
                            .size(11.0)
                            .color(theme.text_muted),
                    );
                });
            });
        });

    // Right Settings Content Area
    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(theme.bg_primary)
                .inner_margin(Margin::symmetric(32, 22)),
        )
        .show(ctx, |ui| {
            // Top bar with active tab title + official circular ESC close button
            ui.horizontal(|ui| {
                let title = match state.settings_tab {
                    SettingsTab::Plugins => "Plugins",
                    SettingsTab::GameMode => "Game Mode & RAM Engine",
                    SettingsTab::Accounts => "Accounts & Multi-Session Vault",
                    SettingsTab::QuickCss => "QuickCSS Live Theme Engine",
                    SettingsTab::EditProfile => "My Profile",
                    SettingsTab::About => "About BuffCord",
                };
                ui.label(
                    RichText::new(title)
                        .strong()
                        .size(20.0)
                        .color(theme.text_header),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (cr, cresp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
                    let cresp = cresp.on_hover_cursor(CursorIcon::PointingHand);
                    ui.painter().circle_stroke(
                        cr.center(),
                        16.0,
                        Stroke::new(
                            1.5_f32,
                            if cresp.hovered() {
                                theme.text_header
                            } else {
                                theme.border_subtle
                            },
                        ),
                    );
                    if cresp.hovered() {
                        ui.painter().circle_filled(
                            cr.center(),
                            15.0,
                            theme.bg_modifier_hover,
                        );
                    }
                    paint_icon(
                        ui.painter(),
                        cr.shrink(10.0),
                        VectorIcon::Close,
                        if cresp.hovered() {
                            theme.text_header
                        } else {
                            theme.text_muted
                        },
                    );
                    if cresp.on_hover_text("Close Settings (ESC)").clicked() {
                        state.show_settings = false;
                    }
                    ui.label(RichText::new("ESC").size(10.5).color(theme.text_muted));
                });
            });

            ui.add_space(12.0);
            hairline_h(ui, theme.border_subtle);
            ui.add_space(16.0);

            ScrollArea::vertical()
                .id_salt("bc_settings_body_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(700.0);
                    match state.settings_tab {
                        SettingsTab::Plugins => {
                            render_settings_plugins(ui, state, config, actions);
                        }
                        SettingsTab::GameMode => {
                            render_settings_game_mode(ui, state, config, actions);
                        }
                        SettingsTab::Accounts => {
                            render_settings_accounts(ui, accounts, actions, &theme, factory_chord);
                        }
                        SettingsTab::QuickCss => {
                            render_settings_quick_css(ui, state, config, actions);
                        }
                        SettingsTab::EditProfile => {
                            render_settings_profile(ui, state, actions);
                        }
                        SettingsTab::About => {
                            render_settings_about(ui, state, actions);
                        }
                    }
                });
        });
}

fn settings_section_header(ui: &mut Ui, label: &str, theme: &BuffCordTheme) {
    ui.label(
        RichText::new(label)
            .strong()
            .size(10.5)
            .color(theme.text_muted),
    );
    ui.add_space(4.0);
}

fn settings_nav_item(
    ui: &mut Ui,
    label: &str,
    badge: Option<String>,
    active: bool,
    theme: &BuffCordTheme,
    on_click: impl FnOnce(),
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    if active || hovered {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(6),
            if active {
                theme.bg_modifier_selected
            } else {
                theme.bg_modifier_hover
            },
        );
    }
    ui.painter().text(
        pos2(rect.min.x + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.5),
        if active || hovered {
            theme.text_header
        } else {
            theme.text_muted
        },
    );
    if let Some(b) = badge {
        let br = Rect::from_center_size(pos2(rect.max.x - 22.0, rect.center().y), vec2(34.0, 18.0));
        ui.painter().rect_filled(
            br,
            CornerRadius::same(9),
            if active {
                theme.accent
            } else {
                Color32::from_rgb(0x28, 0x2A, 0x33)
            },
        );
        ui.painter().text(
            br.center(),
            Align2::CENTER_CENTER,
            b,
            FontId::proportional(10.5),
            if active {
                Color32::WHITE
            } else {
                theme.text_muted
            },
        );
    }
    if resp.clicked() {
        on_click();
    }
}

fn render_settings_plugins(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    config: &mut BuffCordConfig,
    actions: &mut Vec<UiAction>,
) {
    let theme = state.theme.clone();
    ui.label(
        RichText::new("Zero-overhead native Rust plugins — inspired by Vencord, running directly inside BuffCord without JavaScript bloat.")
            .size(13.0)
            .color(theme.text_muted),
    );
    ui.add_space(12.0);

    // Search bar
    Frame::new()
        .fill(theme.bg_tertiary)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (sr, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                paint_icon(ui.painter(), sr, VectorIcon::Search, theme.text_muted);
                ui.add(
                    TextEdit::singleline(&mut state.plugin_search)
                        .frame(false)
                        .desired_width(ui.available_width())
                        .hint_text(
                            RichText::new("Search plugins by name or category...")
                                .size(13.0)
                                .color(theme.text_muted),
                        ),
                );
            });
        });

    ui.add_space(14.0);
    let q = state.plugin_search.trim().to_lowercase();

    for p in BUILTIN_PLUGINS {
        if !q.is_empty()
            && !p.name.to_lowercase().contains(&q)
            && !p.description.to_lowercase().contains(&q)
            && !p.category.to_lowercase().contains(&q)
        {
            continue;
        }
        let mut enabled = config.is_plugin_enabled(p.id);
        Frame::new()
            .fill(theme.bg_secondary)
            .corner_radius(CornerRadius::same(8))
            .stroke(Stroke::new(1.0_f32, theme.border_subtle))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // A panel child otherwise inherits the scroll area's full remaining height;
                // cap it to the actual settings-card content so the toggle doesn't float mid-card.
                ui.set_max_height(104.0);
                ui.horizontal_top(|ui| {
                    // Left vertical text block (explicitly width-bounded so switch stays right!)
                    let text_w = (ui.available_width() - 56.0).max(180.0);
                    ui.allocate_ui_with_layout(
                        vec2(text_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(p.name)
                                        .strong()
                                        .size(14.0)
                                        .color(theme.text_header),
                                );
                                pill_badge(
                                    ui,
                                    p.category,
                                    Color32::from_rgb(0x27, 0x29, 0x33),
                                    theme.text_muted,
                                );
                                if p.vencord_inspired {
                                    pill_badge(
                                        ui,
                                        "VENCORD",
                                        Color32::from_rgb(0x28, 0x2B, 0x4C),
                                        theme.mention_fg,
                                    );
                                }
                            });
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(p.description)
                                    .size(12.5)
                                    .color(theme.text_muted),
                            );
                        },
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if discord_switch(ui, &mut enabled, &theme).changed() {
                            config.set_plugin_enabled(p.id, enabled);
                            if p.id == "quick_css" {
                                state.recompute_theme(config);
                            }
                            if p.id == "no_reply_mention" {
                                state.reply_ping = !enabled;
                            }
                            actions.push(UiAction::SaveConfig);
                        }
                    });
                });
            });
        ui.add_space(8.0);
    }
}

fn render_settings_game_mode(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    config: &mut BuffCordConfig,
    actions: &mut Vec<UiAction>,
) {
    let theme = state.theme.clone();

    // Live 3-column RAM telemetry hero card
    Frame::new()
        .fill(theme.bg_secondary)
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.columns(3, |cols| {
                cols[0].vertical(|ui| {
                    ui.label(RichText::new("ACTIVE RAM").size(10.5).color(theme.text_muted));
                    ui.label(
                        RichText::new(format!("{} MB", state.ram.total_mb))
                            .strong()
                            .size(22.0)
                            .color(theme.green),
                    );
                });
                cols[1].vertical(|ui| {
                    ui.label(RichText::new("PROCESSES").size(10.5).color(theme.text_muted));
                    ui.label(
                        RichText::new(format!("{}", state.ram.process_count.max(1)))
                            .strong()
                            .size(22.0)
                            .color(theme.text_header),
                    );
                });
                cols[2].vertical(|ui| {
                    ui.label(RichText::new("CALL ENGINE").size(10.5).color(theme.text_muted));
                    ui.label(
                        RichText::new(if state.call_window_open {
                            "Active"
                        } else {
                            "0 MB (Idle)"
                        })
                        .strong()
                        .size(18.0)
                        .color(if state.call_window_open {
                            theme.accent
                        } else {
                            theme.text_muted
                        }),
                    );
                });
            });
        });

    ui.add_space(14.0);

    let mut changed = false;
    changed |= setting_toggle_card(
        ui,
        "Auto-Strip when minimized or tabbed out",
        "Drops the GDI frame surface and image textures after a short delay so BuffCord idles around 5-10 MB while gaming.",
        &mut config.game_mode.auto_hibernate,
        &theme,
    );
    changed |= setting_toggle_card(
        ui,
        "Minimize to System Tray on close",
        "Clicking the window X button hides BuffCord to the Windows tray and trims RAM while keeping live pings active.",
        &mut config.game_mode.close_to_tray,
        &theme,
    );
    changed |= setting_toggle_card(
        ui,
        "Authentic Discord Ping Sound",
        "Plays the classic Discord notification ping on mentions and DMs even while stripped in Game Mode.",
        &mut config.game_mode.play_ping_sound,
        &theme,
    );
    changed |= setting_toggle_card(
        ui,
        "Windows Toast Notifications",
        "Shows native Windows desktop notifications for mentions and direct messages.",
        &mut config.game_mode.show_toast_notifications,
        &theme,
    );
    changed |= setting_toggle_card(
        ui,
        "Alert on @everyone & @here",
        "Triggers ping sound and toast notifications for server-wide @everyone/@here pings.",
        &mut config.game_mode.alert_on_everyone,
        &theme,
    );

    if changed {
        actions.push(UiAction::SaveConfig);
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if primary_button(ui, "Test Ping Sound & Toast", &theme).clicked() {
            actions.push(UiAction::TestPing);
        }
        if secondary_button(ui, "Strip to Game Mode Now", &theme).clicked() {
            state.show_settings = false;
            actions.push(UiAction::StripNow);
        }
    });
}

fn setting_toggle_card(
    ui: &mut Ui,
    title: &str,
    desc: &str,
    value: &mut bool,
    theme: &BuffCordTheme,
) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(theme.bg_secondary)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 56.0).max(160.0);
                ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.label(
                        RichText::new(title)
                            .strong()
                            .size(13.5)
                            .color(theme.text_header),
                    );
                    ui.label(RichText::new(desc).size(12.0).color(theme.text_muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if discord_switch(ui, value, theme).changed() {
                        changed = true;
                    }
                });
            });
        });
    ui.add_space(8.0);
    changed
}

fn render_settings_accounts(
    ui: &mut Ui,
    accounts: &AccountStore,
    actions: &mut Vec<UiAction>,
    theme: &BuffCordTheme,
    factory_chord: bool,
) {
    ui.label(
        RichText::new("All account tokens are encrypted with Windows DPAPI (CurrentUser) and stored exclusively on your local PC.")
            .size(13.0)
            .color(theme.text_muted),
    );
    ui.add_space(14.0);

    for acc in &accounts.accounts {
        let is_active = accounts.active_profile_id.as_deref() == Some(acc.profile_id.as_str());
        Frame::new()
            .fill(theme.bg_secondary)
            .corner_radius(CornerRadius::same(8))
            .stroke(Stroke::new(
                1.0_f32,
                if is_active {
                    theme.accent
                } else {
                    theme.border_subtle
                },
            ))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let init = acc
                        .display_name()
                        .chars()
                        .next()
                        .unwrap_or('A')
                        .to_uppercase()
                        .to_string();
                    let _ = paint_avatar(
                        ui,
                        36.0,
                        None,
                        &acc.profile_id,
                        &init,
                        None,
                        theme,
                    );
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(acc.display_name())
                                    .strong()
                                    .size(14.0)
                                    .color(theme.text_header),
                            );
                            if is_active {
                                pill_badge(ui, "ACTIVE", theme.green, Color32::WHITE);
                            }
                        });
                        if !acc.username.is_empty() {
                            ui.label(
                                RichText::new(format!("@{}", acc.username))
                                    .size(12.0)
                                    .color(theme.text_muted),
                            );
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if danger_button(ui, "Remove", theme).clicked() {
                            actions.push(UiAction::RemoveAccount(acc.profile_id.clone()));
                        }
                        if !is_active && secondary_button(ui, "Switch", theme).clicked() {
                            actions.push(UiAction::SwitchAccount(acc.profile_id.clone()));
                        }
                    });
                });
            });
        ui.add_space(8.0);
    }

    ui.add_space(8.0);
    if factory_chord {
        if danger_button(ui, "Factory Reset BuffCord (Wipe All Local Data)", theme).clicked() {
            actions.push(UiAction::FactoryReset);
        }
    } else if primary_button(ui, "Add Another Discord Account", theme).clicked() {
        actions.push(UiAction::StartAddAccount);
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new("Factory Reset: Press Ctrl + Alt + Shift + F anywhere (or hold Ctrl + Shift + Alt and click Add Account).")
            .size(11.5)
            .color(theme.text_muted),
    );
}

fn render_settings_quick_css(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    config: &mut BuffCordConfig,
    actions: &mut Vec<UiAction>,
) {
    let theme = state.theme.clone();
    ui.label(
        RichText::new("Customize BuffCord live with standard Discord/Vencord CSS variables (:root { --background-primary: ... }).")
            .size(13.0)
            .color(theme.text_muted),
    );
    ui.add_space(10.0);

    ui.horizontal(|ui| {
        if secondary_button(ui, "Discord Refresh (Default)", &theme).clicked() {
            state.quick_css_draft.clear();
            config.quick_css.clear();
            state.recompute_theme(config);
            actions.push(UiAction::SaveConfig);
        }
        if secondary_button(ui, "Midnight Obsidian", &theme).clicked() {
            state.quick_css_draft = PRESET_MIDNIGHT_CSS.to_string();
            config.quick_css = state.quick_css_draft.clone();
            config.set_plugin_enabled("quick_css", true);
            state.recompute_theme(config);
            actions.push(UiAction::SaveConfig);
        }
        if secondary_button(ui, "Pure OLED Black", &theme).clicked() {
            state.quick_css_draft = PRESET_OLED_BLACK_CSS.to_string();
            config.quick_css = state.quick_css_draft.clone();
            config.set_plugin_enabled("quick_css", true);
            state.recompute_theme(config);
            actions.push(UiAction::SaveConfig);
        }
    });

    ui.add_space(12.0);
    Frame::new()
        .fill(theme.bg_tertiary)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.add(
                TextEdit::multiline(&mut state.quick_css_draft)
                    .code_editor()
                    .frame(false)
                    .desired_rows(14)
                    .desired_width(ui.available_width()),
            );
        });

    ui.add_space(12.0);
    if primary_button(ui, "Apply & Save QuickCSS", &theme).clicked() {
        config.quick_css = state.quick_css_draft.clone();
        config.set_plugin_enabled("quick_css", true);
        state.recompute_theme(config);
        actions.push(UiAction::SaveConfig);
        state.notify_banner("QuickCSS applied!");
    }
}

fn render_settings_profile(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    actions: &mut Vec<UiAction>,
) {
    let theme = state.theme.clone();
    ui.label(
        RichText::new("Update your Discord Display Name, Pronouns, and About Me directly from BuffCord.")
            .size(13.0)
            .color(theme.text_muted),
    );
    ui.add_space(14.0);

    Frame::new()
        .fill(theme.bg_secondary)
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                labeled_dark_input(ui, "DISPLAY NAME", &mut state.edit_display_name, false, &theme);
                ui.add_space(12.0);
                labeled_dark_input(ui, "PRONOUNS", &mut state.edit_pronouns, false, &theme);
                ui.add_space(12.0);
                ui.label(
                    RichText::new("ABOUT ME")
                        .strong()
                        .size(11.0)
                        .color(theme.text_muted),
                );
                ui.add_space(4.0);
                Frame::new()
                    .fill(theme.bg_tertiary)
                    .corner_radius(CornerRadius::same(6))
                    .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.add(
                            TextEdit::multiline(&mut state.edit_bio)
                                .frame(false)
                                .desired_rows(4)
                                .desired_width(ui.available_width()),
                        );
                    });

                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, "Save Profile Changes", &theme).clicked() {
                        state.edit_profile_status = Some("Saving...".to_string());
                        actions.push(UiAction::SaveOwnProfile {
                            global_name: state.edit_display_name.clone(),
                            bio: state.edit_bio.clone(),
                            pronouns: state.edit_pronouns.clone(),
                        });
                    }
                    if let Some(st) = &state.edit_profile_status {
                        ui.label(RichText::new(st).size(12.5).color(theme.text_normal));
                    }
                });
            });
        });
}

fn render_settings_about(ui: &mut Ui, state: &BuffCordUiState, actions: &mut Vec<UiAction>) {
    let theme = state.theme.clone();
    Frame::new()
        .fill(theme.bg_secondary)
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("BuffCord v{}", state.version))
                        .strong()
                        .size(18.0)
                        .color(theme.text_header),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Ultra-lightweight pure-Rust Windows Discord client engineered by Buffer.")
                        .size(13.0)
                        .color(theme.text_muted),
                );
                ui.add_space(14.0);
                hairline_h(ui, theme.border_subtle);
                ui.add_space(12.0);
                for line in [
                    "Renderer: 100% Native Rust egui + Win32 GDI DIBSection (zero GPU driver RAM bloat)",
                    "Memory Footprint: ~17-22 MB active, ~5-10 MB in stripped Game Mode",
                    "Networking: Native Rust Discord Gateway v9 (zlib-stream) + REST v9 over rustls",
                    "Security: Windows DPAPI encrypted local multi-account token vault",
                    "Calls: Zero-idle on-demand WebView2 voice/video/screen-share popup (destroyed on exit)",
                    "Factory Reset: Press Ctrl + Alt + Shift + F anywhere in BuffCord (or hold Ctrl + Shift + Alt + click Add Account)",
                ] {
                    ui.label(RichText::new(line).size(12.5).color(theme.text_normal));
                    ui.add_space(3.0);
                }
                ui.add_space(14.0);
                if secondary_button(ui, "Open BuffCord on GitHub", &theme).clicked() {
                    actions.push(UiAction::OpenUrl(
                        "https://github.com/bufferclick/BuffCord".to_string(),
                    ));
                }
            });
        });
}

// ============================================================================
// 8. TWO-COLUMN MODERN DISCORD LOGIN SCREEN
// ============================================================================

fn render_login_screen(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    accounts: &AccountStore,
    actions: &mut Vec<UiAction>,
    factory_chord: bool,
) {
    // The login page is deliberately a pure black-and-white experience, independent of
    // any saved QuickCSS / Discord theme, with the sign-in card centered in the window.
    let mut theme = state.theme.clone();
    theme.bg_tertiary = Color32::from_rgb(0x00, 0x00, 0x00);
    theme.bg_secondary = Color32::from_rgb(0x00, 0x00, 0x00);
    theme.bg_user_panel = Color32::from_rgb(0x08, 0x08, 0x08);
    theme.bg_primary = Color32::from_rgb(0x00, 0x00, 0x00);
    theme.bg_floating = Color32::from_rgb(0x08, 0x08, 0x08);
    theme.bg_composer = Color32::from_rgb(0x16, 0x16, 0x16);
    theme.bg_modifier_selected = Color32::from_rgb(0x2A, 0x2A, 0x2A);
    theme.bg_modifier_hover = Color32::from_rgb(0x20, 0x20, 0x20);
    theme.bg_message_hover = Color32::from_rgb(0x20, 0x20, 0x20);
    // Primary actions use a black fill with white labels (avoid the old white-on-white button).
    theme.accent = Color32::BLACK;
    theme.accent_hover = Color32::from_rgb(0x28, 0x28, 0x28);
    theme.text_header = Color32::WHITE;
    theme.text_normal = Color32::from_rgb(0xE8, 0xE8, 0xE8);
    theme.text_muted = Color32::from_rgb(0xA0, 0xA0, 0xA0);
    theme.text_link = Color32::WHITE;
    theme.mention_bg = Color32::from_rgb(0x2A, 0x2A, 0x2A);
    theme.mention_fg = Color32::WHITE;
    theme.border_subtle = Color32::from_rgb(0x4A, 0x4A, 0x4A);
    theme.green = Color32::WHITE;
    theme.yellow = Color32::WHITE;
    theme.red = Color32::from_rgb(0xC0, 0xC0, 0xC0);

    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme.bg_tertiary))
        .show(ctx, |_ui| {
            // Use a viewport-anchored Area. centered_and_justified expands its child to the
            // remaining panel height in egui, which placed this variable-height card at the top.
            Area::new(Id::new("bc_login_center_card"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                Frame::new()
                    .fill(Color32::from_rgb(0x08, 0x08, 0x08))
                    .corner_radius(CornerRadius::same(12))
                    .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                    .inner_margin(Margin::same(32))
                    .show(ui, |ui| {
                        ui.set_max_width(760.0);

                        ui.horizontal_top(|ui| {
                            // LEFT COLUMN: Email / Password / 2FA / Token Login (410px)
                            ui.allocate_ui_with_layout(
                                vec2(410.0, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        let (ir, _) = ui.allocate_exact_size(
                                            vec2(26.0, 26.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            ir,
                                            CornerRadius::same(7),
                                            Color32::WHITE,
                                        );
                                        paint_icon(
                                            ui.painter(),
                                            ir.shrink(6.0),
                                            VectorIcon::Lightning,
                                            Color32::BLACK,
                                        );
                                        ui.label(
                                            RichText::new("BuffCord")
                                                .strong()
                                                .size(16.0)
                                                .color(theme.text_header),
                                        );
                                    });

                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("Welcome back!")
                                            .strong()
                                            .size(22.0)
                                            .color(theme.text_header),
                                    );
                                    ui.label(
                                        RichText::new("Sign in with Discord — zero Electron, ~18 MB RAM.")
                                            .size(13.0)
                                            .color(theme.text_muted),
                                    );

                                    ui.add_space(16.0);
                                    // Clean segmented mode toggle
                                    ui.horizontal(|ui| {
                                        for (tab, lbl) in [
                                            (LoginTab::EmailPassword, "Email & Password"),
                                            (LoginTab::Token, "Token"),
                                        ] {
                                            let active = state.login_tab == tab
                                                || (state.login_tab == LoginTab::QrCode
                                                    && tab == LoginTab::EmailPassword);
                                            if styled_button_sized(
                                                ui,
                                                lbl,
                                                vec2(128.0, 28.0),
                                                if active {
                                                    theme.bg_modifier_selected
                                                } else {
                                                    theme.bg_tertiary
                                                },
                                                theme.bg_modifier_hover,
                                                if active {
                                                    theme.text_header
                                                } else {
                                                    theme.text_muted
                                                },
                                                Some(theme.border_subtle),
                                                12.0,
                                            )
                                            .clicked()
                                            {
                                                state.login_tab = tab;
                                            }
                                        }
                                    });

                                    ui.add_space(14.0);

                                    if state.login_tab == LoginTab::Token {
                                        labeled_dark_input(
                                            ui,
                                            "DISCORD TOKEN",
                                            &mut state.login_token_input,
                                            true,
                                            &theme,
                                        );
                                        ui.add_space(14.0);
                                        if primary_button_wide(
                                            ui,
                                            if state.login_busy {
                                                "Verifying..."
                                            } else {
                                                "Sign In with Token"
                                            },
                                            410.0,
                                            &theme,
                                        )
                                        .clicked()
                                            && !state.login_busy
                                        {
                                            let tok = state.login_token_input.trim().to_string();
                                            if !tok.is_empty() {
                                                state.login_busy = true;
                                                state.login_error = None;
                                                actions.push(UiAction::SubmitTokenLogin(tok));
                                            }
                                        }
                                    } else if let Some(ticket) = state.login_mfa_ticket.clone() {
                                        labeled_dark_input(
                                            ui,
                                            "6-DIGIT 2FA AUTHENTICATOR CODE",
                                            &mut state.login_mfa_code,
                                            false,
                                            &theme,
                                        );
                                        ui.add_space(14.0);
                                        if primary_button_wide(ui, "Verify 2FA Code", 410.0, &theme)
                                            .clicked()
                                            && !state.login_busy
                                        {
                                            state.login_busy = true;
                                            actions.push(UiAction::SubmitMfaCode {
                                                ticket,
                                                code: state.login_mfa_code.trim().to_string(),
                                            });
                                        }
                                    } else {
                                        labeled_dark_input(
                                            ui,
                                            "EMAIL OR PHONE NUMBER",
                                            &mut state.login_email,
                                            false,
                                            &theme,
                                        );
                                        ui.add_space(12.0);
                                        labeled_dark_input(
                                            ui,
                                            "PASSWORD",
                                            &mut state.login_password,
                                            true,
                                            &theme,
                                        );
                                        ui.add_space(16.0);
                                        if primary_button_wide(
                                            ui,
                                            if state.login_busy {
                                                "Logging in..."
                                            } else {
                                                "Log In"
                                            },
                                            410.0,
                                            &theme,
                                        )
                                        .clicked()
                                            && !state.login_busy
                                        {
                                            state.login_busy = true;
                                            state.login_error = None;
                                            actions.push(UiAction::SubmitEmailLogin {
                                                email: state.login_email.trim().to_string(),
                                                password: state.login_password.clone(),
                                            });
                                        }

                                        if state.login_needs_captcha {
                                            ui.add_space(8.0);
                                            if secondary_button(
                                                ui,
                                                "Continue in Discord Login Window",
                                                &theme,
                                            )
                                            .clicked()
                                            {
                                                actions.push(UiAction::OpenCaptchaLoginWindow);
                                            }
                                        }
                                    }

                                    if let Some(st) = &state.login_status {
                                        ui.add_space(10.0);
                                        ui.label(
                                            RichText::new(st)
                                                .size(12.0)
                                                .color(theme.text_header),
                                        );
                                    }
                                    if let Some(err) = &state.login_error {
                                        ui.add_space(8.0);
                                        ui.label(RichText::new(err).size(12.0).color(theme.red));
                                    }

                                    // Existing saved accounts quick-return bar
                                    if !accounts.accounts.is_empty() {
                                        ui.add_space(14.0);
                                        hairline_h(ui, theme.border_subtle);
                                        ui.add_space(10.0);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new("Saved accounts:")
                                                    .size(12.0)
                                                    .color(theme.text_muted),
                                            );
                                            for acc in &accounts.accounts {
                                                let dname = acc.display_name();
                                                if secondary_button(ui, &dname, &theme).clicked() {
                                                    actions.push(UiAction::SwitchAccount(
                                                        acc.profile_id.clone(),
                                                    ));
                                                }
                                            }
                                        });
                                    }

                                    if factory_chord {
                                        ui.add_space(12.0);
                                        if danger_button(
                                            ui,
                                            "Factory Reset BuffCord (Wipe All Local Data)",
                                            &theme,
                                        )
                                        .clicked()
                                        {
                                            actions.push(UiAction::FactoryReset);
                                        }
                                    }
                                },
                            );

                            ui.add_space(24.0);

                            // RIGHT COLUMN: Official Discord QR Code Remote Auth (256px)
                            ui.allocate_ui_with_layout(
                                vec2(256.0, 0.0),
                                Layout::top_down(Align::Center),
                                |ui| {
                                    ui.add_space(8.0);
                                    if let Some(qr) = &state.qr_matrix {
                                        let qr_px = 176.0;
                                        Frame::new()
                                            .fill(Color32::WHITE)
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(Margin::same(10))
                                            .show(ui, |ui| {
                                                let (rect, _) = ui.allocate_exact_size(
                                                    vec2(qr_px, qr_px),
                                                    Sense::hover(),
                                                );
                                                let cell = qr_px / qr.width.max(1) as f32;
                                                let p = ui.painter();
                                                for y in 0..qr.width {
                                                    for x in 0..qr.width {
                                                        if qr.dark_modules[y * qr.width + x] {
                                                            p.rect_filled(
                                                                Rect::from_min_size(
                                                                    pos2(
                                                                        rect.min.x + x as f32 * cell,
                                                                        rect.min.y + y as f32 * cell,
                                                                    ),
                                                                    vec2(cell + 0.3, cell + 0.3),
                                                                ),
                                                                CornerRadius::ZERO,
                                                                Color32::BLACK,
                                                            );
                                                        }
                                                    }
                                                }
                                            });
                                    } else {
                                        Frame::new()
                                            .fill(theme.bg_tertiary)
                                            .corner_radius(CornerRadius::same(10))
                                            .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                                            .show(ui, |ui| {
                                                let (r, _) = ui.allocate_exact_size(
                                                    vec2(196.0, 196.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().text(
                                                    r.center(),
                                                    Align2::CENTER_CENTER,
                                                    "Generating QR...",
                                                    FontId::proportional(13.0),
                                                    theme.text_muted,
                                                );
                                            });
                                    }

                                    ui.add_space(14.0);
                                    ui.label(
                                        RichText::new("Log in with QR Code")
                                            .strong()
                                            .size(16.0)
                                            .color(theme.text_header),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(&state.qr_status)
                                            .size(12.0)
                                            .color(theme.text_muted),
                                    );
                                    ui.add_space(10.0);
                                    if secondary_button(ui, "Refresh QR Code", &theme).clicked() {
                                        actions.push(UiAction::RefreshQrLogin);
                                    }
                                },
                            );
                        });
                    });
            });
        });
}

fn labeled_dark_input(
    ui: &mut Ui,
    label: &str,
    value: &mut String,
    password: bool,
    theme: &BuffCordTheme,
) {
    ui.label(
        RichText::new(label)
            .strong()
            .size(11.0)
            .color(theme.text_muted),
    );
    ui.add_space(4.0);
    Frame::new()
        .fill(theme.bg_tertiary)
        .corner_radius(CornerRadius::same(6))
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .inner_margin(Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.add(
                TextEdit::singleline(value)
                    .password(password)
                    .frame(false)
                    .font(FontId::proportional(14.0))
                    .desired_width(ui.available_width()),
            );
        });
}

// ============================================================================
// 9. FLOATING POPOUTS & DIMMED-BACKDROP NATIVE PROFILE CARD
// ============================================================================

fn render_account_switcher_popout(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    accounts: &AccountStore,
    actions: &mut Vec<UiAction>,
    factory_chord: bool,
) {
    let theme = state.theme.clone();
    let screen = ctx.screen_rect();
    Area::new(Id::new("bc_account_popout"))
        .order(Order::Foreground)
        .fixed_pos(pos2(76.0, (screen.max.y - 290.0).max(48.0)))
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme.bg_floating)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(236.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("SWITCH ACCOUNTS")
                                    .strong()
                                    .size(11.0)
                                    .color(theme.text_muted),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(
                                    ui,
                                    VectorIcon::Close,
                                    20.0,
                                    false,
                                    "Close",
                                    &theme,
                                )
                                .clicked()
                                {
                                    state.show_account_menu = false;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        for acc in &accounts.accounts {
                            let active = accounts.active_profile_id.as_deref()
                                == Some(acc.profile_id.as_str());
                            let label = if active {
                                format!("{} (Active)", acc.display_name())
                            } else {
                                acc.display_name()
                            };
                            if styled_button_sized(
                                ui,
                                &label,
                                vec2(236.0, 32.0),
                                if active {
                                    theme.bg_modifier_selected
                                } else {
                                    Color32::TRANSPARENT
                                },
                                theme.bg_modifier_hover,
                                if active {
                                    theme.text_header
                                } else {
                                    theme.text_normal
                                },
                                None,
                                13.0,
                            )
                            .clicked()
                            {
                                state.show_account_menu = false;
                                if !active {
                                    actions.push(UiAction::SwitchAccount(acc.profile_id.clone()));
                                }
                            }
                        }
                        ui.add_space(6.0);
                        hairline_h(ui, theme.border_subtle);
                        ui.add_space(8.0);
                        if factory_chord {
                            if danger_button(ui, "Factory Reset BuffCord", &theme).clicked() {
                                state.show_account_menu = false;
                                actions.push(UiAction::FactoryReset);
                            }
                        } else if primary_button_wide(ui, "Add Account", 236.0, &theme).clicked() {
                            state.show_account_menu = false;
                            actions.push(UiAction::StartAddAccount);
                        }
                    });
                });
        });
}

fn render_status_popout(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    actions: &mut Vec<UiAction>,
) {
    let theme = state.theme.clone();
    let screen = ctx.screen_rect();
    Area::new(Id::new("bc_status_popout"))
        .order(Order::Foreground)
        .fixed_pos(pos2(76.0, (screen.max.y - 240.0).max(48.0)))
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme.bg_floating)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(196.0);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("SET STATUS")
                                .strong()
                                .size(10.5)
                                .color(theme.text_muted),
                        );
                        ui.add_space(6.0);
                        for (st, label) in [
                            (PresenceStatus::Online, "Online"),
                            (PresenceStatus::Idle, "Idle"),
                            (PresenceStatus::Dnd, "Do Not Disturb"),
                            (PresenceStatus::Offline, "Invisible"),
                        ] {
                            let active = state.self_status == st;
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(196.0, 30.0), Sense::click());
                            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                            if active || resp.hovered() {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::same(6),
                                    if active {
                                        theme.bg_modifier_selected
                                    } else {
                                        theme.bg_modifier_hover
                                    },
                                );
                            }
                            ui.painter().circle_filled(
                                pos2(r.min.x + 14.0, r.center().y),
                                4.5,
                                status_color(st, &theme),
                            );
                            ui.painter().text(
                                pos2(r.min.x + 28.0, r.center().y),
                                Align2::LEFT_CENTER,
                                label,
                                FontId::proportional(13.0),
                                theme.text_header,
                            );
                            if resp.clicked() {
                                state.self_status = st;
                                state.show_status_menu = false;
                                actions.push(UiAction::SetPresence(st));
                            }
                        }
                    });
                });
        });
}

fn render_pins_popout(ctx: &egui::Context, state: &mut BuffCordUiState) {
    let theme = state.theme.clone();
    let screen = ctx.screen_rect();
    Area::new(Id::new("bc_pins_popout"))
        .order(Order::Foreground)
        .fixed_pos(pos2((screen.max.x - 410.0).max(80.0), 86.0))
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme.bg_floating)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(380.0);
                    ui.set_max_height(460.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Pinned Messages")
                                    .strong()
                                    .size(14.5)
                                    .color(theme.text_header),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(
                                    ui,
                                    VectorIcon::Close,
                                    22.0,
                                    false,
                                    "Close",
                                    &theme,
                                )
                                .clicked()
                                {
                                    state.show_pins = false;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        hairline_h(ui, theme.border_subtle);
                        ui.add_space(8.0);
                        if state.pins_loading {
                            ui.label(RichText::new("Loading pins...").color(theme.text_muted));
                        } else if state.pins_messages.is_empty() {
                            ui.label(
                                RichText::new("No pinned messages in this channel.")
                                    .color(theme.text_muted),
                            );
                        } else {
                            ScrollArea::vertical()
                                .max_height(380.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for m in &state.pins_messages {
                                        Frame::new()
                                            .fill(theme.bg_secondary)
                                            .corner_radius(CornerRadius::same(8))
                                            .inner_margin(Margin::same(10))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.vertical(|ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(m.author.display_name())
                                                                .strong()
                                                                .size(12.5)
                                                                .color(theme.text_header),
                                                        );
                                                        ui.label(
                                                            RichText::new(format_message_timestamp(
                                                                &m.timestamp,
                                                            ))
                                                            .size(10.5)
                                                            .color(theme.text_muted),
                                                        );
                                                    });
                                                    ui.label(
                                                        RichText::new(&m.content)
                                                            .size(12.5)
                                                            .color(theme.text_normal),
                                                    );
                                                });
                                            });
                                        ui.add_space(6.0);
                                    }
                                });
                        }
                    });
                });
        });
}

fn render_search_popout(ctx: &egui::Context, state: &mut BuffCordUiState) {
    let theme = state.theme.clone();
    let screen = ctx.screen_rect();
    Area::new(Id::new("bc_search_popout"))
        .order(Order::Foreground)
        .fixed_pos(pos2((screen.max.x - 420.0).max(80.0), 86.0))
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme.bg_floating)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(390.0);
                    ui.set_max_height(460.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("Search: \"{}\"", state.search_query))
                                    .strong()
                                    .size(14.0)
                                    .color(theme.text_header),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(
                                    ui,
                                    VectorIcon::Close,
                                    22.0,
                                    false,
                                    "Close",
                                    &theme,
                                )
                                .clicked()
                                {
                                    state.show_search_results = false;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        hairline_h(ui, theme.border_subtle);
                        ui.add_space(8.0);
                        if state.search_loading {
                            ui.label(RichText::new("Searching...").color(theme.text_muted));
                        } else if state.search_results.is_empty() {
                            ui.label(
                                RichText::new("No matching messages found.")
                                    .color(theme.text_muted),
                            );
                        } else {
                            ScrollArea::vertical()
                                .max_height(380.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for m in &state.search_results {
                                        Frame::new()
                                            .fill(theme.bg_secondary)
                                            .corner_radius(CornerRadius::same(8))
                                            .inner_margin(Margin::same(10))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(m.author.display_name())
                                                            .strong()
                                                            .size(12.5)
                                                            .color(theme.text_header),
                                                    );
                                                    ui.label(
                                                        RichText::new(&m.content)
                                                            .size(12.5)
                                                            .color(theme.text_normal),
                                                    );
                                                });
                                            });
                                        ui.add_space(6.0);
                                    }
                                });
                        }
                    });
                });
        });
}

fn render_image_lightbox_overlay<F>(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    let Some(url) = state.lightbox_image_url.clone() else {
        return;
    };
    let screen = ctx.screen_rect();
    Area::new(Id::new("bc_image_lightbox_backdrop"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(220));
            if response.clicked() {
                state.lightbox_image_url = None;
            }
        });

    let max_w = (screen.width() - 72.0).clamp(220.0, 1120.0);
    let max_h = (screen.height() - 160.0).clamp(160.0, 760.0);
    let card_w = max_w.min(screen.width() - 32.0);
    let card_h = (max_h + 58.0).min(screen.height() - 32.0);
    let pos = pos2((screen.center().x - card_w * 0.5).max(16.0),
                   (screen.center().y - card_h * 0.5).max(16.0));
    Area::new(Id::new("bc_image_lightbox"))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            Frame::new()
                .fill(Color32::from_rgb(16, 16, 18))
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(card_w - 24.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Image preview").strong().color(theme.text_header));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if secondary_button(ui, "Close  ×", &theme).clicked() {
                                state.lightbox_image_url = None;
                            }
                            if secondary_button(ui, "Open Original in Browser", &theme).clicked() {
                                actions.push(UiAction::OpenUrl(url.clone()));
                            }
                        });
                    });
                    ui.add_space(8.0);
                    if let Some(tex) = images
                        .get_or_request(&url, ImageKind::Lightbox, rt, on_image.clone())
                        .cloned()
                    {
                        let size = tex.size_vec2();
                        let scale = (max_w / size.x.max(1.0)).min(max_h / size.y.max(1.0)).min(1.0);
                        let shown = size * scale;
                        ui.add(egui::Image::new((tex.id(), shown)));
                    } else {
                        ui.allocate_ui(vec2(card_w - 48.0, max_h), |ui| {
                            ui.centered_and_justified(|ui| {
                                ui.label(RichText::new("Loading full-size image…").color(theme.text_muted));
                            });
                        });
                    }
                });
        });
}

fn render_profile_card_overlay<F>(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Send + Sync + Clone + 'static,
{
    let theme = state.theme.clone();
    let Some(prof) = state.active_profile.clone() else {
        return;
    };
    let screen = ctx.screen_rect();

    // Full-screen dimmed backdrop (click outside card to dismiss cleanly)
    Area::new(Id::new("bc_profile_backdrop"))
        .order(Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(140));
            if resp.clicked() {
                state.active_profile = None;
            }
        });

    let card_w = 348.0;
    let card_pos = pos2(
        (screen.center().x - card_w * 0.5).max(20.0),
        (screen.center().y - 230.0).max(44.0),
    );
    let pres = state.presences.get(&prof.user.id).cloned();
    let st = pres
        .as_ref()
        .map(|p| p.status)
        .unwrap_or(PresenceStatus::Offline);
    let banner_col = prof
        .accent_color
        .map(rgb_from_u32)
        .unwrap_or_else(|| fallback_avatar_color(&prof.user.id));

    Area::new(Id::new("bc_profile_card"))
        .order(Order::Foreground)
        .fixed_pos(card_pos)
        .show(ctx, |ui| {
            Frame::new()
                .fill(Color32::from_rgb(0x18, 0x19, 0x1E))
                .corner_radius(CornerRadius::same(12))
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .show(ui, |ui| {
                    ui.set_width(card_w);
                    ScrollArea::vertical()
                        .id_salt("bc_profile_card_scroll")
                        .max_height((screen.height() - 120.0).max(220.0))
                        .show(ui, |ui| {
                    ui.vertical(|ui| {
                        // Top 96px banner
                        let (banner_r, _) =
                            ui.allocate_exact_size(vec2(card_w, 96.0), Sense::hover());
                        if let Some(b_hash) = &prof.banner {
                            let ext = if b_hash.starts_with("a_") { "gif" } else { "png" };
                            let url = format!(
                                "https://cdn.discordapp.com/banners/{}/{b_hash}.{ext}?size=512",
                                prof.user.id
                            );
                            if let Some(tex) = images
                                .get_or_request(&url, ImageKind::Banner, rt, on_image.clone())
                                .cloned()
                            {
                                ui.painter().image(
                                    tex.id(),
                                    banner_r,
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else {
                                ui.painter().rect_filled(
                                    banner_r,
                                    CornerRadius {
                                        nw: 12,
                                        ne: 12,
                                        sw: 0,
                                        se: 0,
                                    },
                                    banner_col,
                                );
                            }
                        } else {
                            ui.painter().rect_filled(
                                banner_r,
                                CornerRadius {
                                    nw: 12,
                                    ne: 12,
                                    sw: 0,
                                    se: 0,
                                },
                                banner_col,
                            );
                        }

                        // Close button top-right of banner
                        let close_r = Rect::from_min_size(
                            pos2(banner_r.max.x - 34.0, banner_r.min.y + 10.0),
                            vec2(24.0, 24.0),
                        );
                        let cresp = ui
                            .interact(close_r, Id::new("bc_prof_close"), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        ui.painter().circle_filled(
                            close_r.center(),
                            12.0,
                            Color32::from_black_alpha(140),
                        );
                        paint_icon(
                            ui.painter(),
                            close_r.shrink(6.0),
                            VectorIcon::Close,
                            Color32::WHITE,
                        );
                        if cresp.clicked() {
                            state.active_profile = None;
                        }

                        // Profile content area
                        Frame::new()
                            .inner_margin(Margin::same(16))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        let av_tex = prof.user.avatar_url(128).and_then(|url| {
                                            images
                                                .get_or_request(
                                                    &url,
                                                    ImageKind::Avatar,
                                                    rt,
                                                    on_image.clone(),
                                                )
                                                .cloned()
                                        });
                                        let _ = paint_avatar(
                                            ui,
                                            68.0,
                                            av_tex.as_ref(),
                                            &prof.user.id,
                                            &prof.user.initial(),
                                            Some((st, Color32::from_rgb(0x18, 0x19, 0x1E))),
                                            &theme,
                                        );
                                        ui.add_space(6.0);
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(
                                                    prof.guild_nick
                                                        .as_deref()
                                                        .unwrap_or_else(|| prof.user.display_name()),
                                                )
                                                .strong()
                                                .size(17.5)
                                                .color(theme.text_header),
                                            );
                                            ui.label(
                                                RichText::new(format!("@{}", prof.user.username))
                                                    .size(12.5)
                                                    .color(theme.text_muted),
                                            );
                                            if !prof.pronouns.is_empty() {
                                                ui.label(
                                                    RichText::new(&prof.pronouns)
                                                        .size(11.5)
                                                        .color(theme.text_muted),
                                                );
                                            }
                                        });
                                    });

                                    ui.add_space(12.0);
                                    // Inner dark details card
                                    Frame::new()
                                        .fill(theme.bg_tertiary)
                                        .corner_radius(CornerRadius::same(8))
                                        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                                        .inner_margin(Margin::same(12))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.vertical(|ui| {
                                                if prof.loading {
                                                    ui.label(
                                                        RichText::new("Loading profile details...")
                                                            .size(12.0)
                                                            .color(theme.text_muted),
                                                    );
                                                }
                                                if let Some(error) = &prof.error {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "Showing cached user details — profile info unavailable: {error}"
                                                        ))
                                                        .size(11.5)
                                                        .color(theme.text_muted),
                                                    );
                                                }
                                                if let Some(p) = &pres {
                                                    if let Some(cs) = &p.custom_status {
                                                        ui.label(
                                                            RichText::new(cs)
                                                                .size(12.5)
                                                                .color(theme.text_normal),
                                                        );
                                                        ui.add_space(8.0);
                                                    }
                                                }
                                                if !prof.bio.trim().is_empty() {
                                                    ui.label(
                                                        RichText::new("ABOUT ME")
                                                            .strong()
                                                            .size(10.5)
                                                            .color(theme.text_muted),
                                                    );
                                                    ui.label(
                                                        RichText::new(&prof.bio)
                                                            .size(12.5)
                                                            .color(theme.text_normal),
                                                    );
                                                    ui.add_space(8.0);
                                                }
                                                ui.label(
                                                    RichText::new("DISCORD MEMBER SINCE")
                                                        .strong()
                                                        .size(10.5)
                                                        .color(theme.text_muted),
                                                );
                                                ui.label(
                                                    RichText::new(snowflake_to_date_string(
                                                        &prof.user.id,
                                                    ))
                                                    .size(12.5)
                                                    .color(theme.text_normal),
                                                );

                                                if !prof.guild_roles.is_empty() {
                                                    ui.add_space(8.0);
                                                    ui.label(
                                                        RichText::new("ROLES")
                                                            .strong()
                                                            .size(10.5)
                                                            .color(theme.text_muted),
                                                    );
                                                    ui.add_space(3.0);
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.spacing_mut().item_spacing =
                                                            vec2(4.0, 4.0);
                                                        for role in prof.guild_roles.iter().take(10)
                                                        {
                                                            let rc = if role.color != 0 {
                                                                rgb_from_u32(role.color)
                                                            } else {
                                                                theme.text_normal
                                                            };
                                                            pill_badge(
                                                                ui,
                                                                &role.name,
                                                                Color32::from_rgb(0x23, 0x25, 0x2E),
                                                                rc,
                                                            );
                                                        }
                                                    });
                                                }

                                                if !prof.mutual_guilds.is_empty()
                                                    || prof.mutual_friends_count > 0
                                                {
                                                    ui.add_space(8.0);
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{} Mutual Servers  |  {} Mutual Friends",
                                                            prof.mutual_guilds.len(),
                                                            prof.mutual_friends_count
                                                        ))
                                                        .size(11.5)
                                                        .color(theme.text_muted),
                                                    );
                                                }
                                            });
                                        });

                                    ui.add_space(12.0);
                                    ui.horizontal(|ui| {
                                        if primary_button(ui, "Message", &theme).clicked() {
                                            actions
                                                .push(UiAction::OpenDmWithUser(prof.user.id.clone()));
                                            state.active_profile = None;
                                        }
                                        if secondary_button(ui, "Copy User ID", &theme).clicked() {
                                            actions.push(UiAction::CopyText(prof.user.id.clone()));
                                            state.notify_banner("Copied User ID!");
                                        }
                                    });
                                    });
                                });
                    });
                        });
                });
        });
}
