//! Pure-Rust Native Discord UI for BuffCord (`BC.exe`).
//! Zero emojis in BuffCord chrome, pixel-faithful Discord dark aesthetic, live CSS theming,
//! non-blank native Profile Cards, Quests, Friends, Search, Pins, QR/Email/Token Login,
//! and on-demand Voice/Video/ScreenShare Call launching.

pub mod markdown;
pub mod widgets;

use crate::accounts::AccountStore;
use crate::config::BuffCordConfig;
use crate::css::{BuffCordTheme, PRESET_MIDNIGHT_CSS, PRESET_OLED_BLACK_CSS};
use crate::discord::images::{DecodedImage, ImageCache, ImageKind};
use crate::discord::remote_auth::QrMatrix;
use crate::discord::{
    format_message_timestamp, snowflake_to_date_string, DiscordChannel, DiscordGuild,
    DiscordMessage, DiscordProfile, DiscordQuest, DiscordUser, MemberListRow, PresenceStatus,
    ReadStateTracker, Relationship, UserPresence,
};
use crate::memory::MemoryStats;
use crate::plugins::BUILTIN_PLUGINS;
use crate::ui::markdown::{render_markdown, MarkdownClick, MarkdownContext};
use crate::ui::widgets::{
    discord_switch, fallback_avatar_color, icon_button, paint_avatar, paint_icon, rgb_from_u32,
    status_color, VectorIcon,
};
use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, RichText,
    ScrollArea, Sense, Stroke, TextEdit, Ui,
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
    pub dm_channels: Vec<DiscordChannel>,
    pub relationships: Vec<Relationship>,
    pub users: HashMap<String, DiscordUser>,
    pub presences: HashMap<String, UserPresence>,
    pub messages: HashMap<String, Vec<DiscordMessage>>,
    pub loading_channels: HashSet<String>,
    pub member_lists: HashMap<String, Vec<MemberListRow>>,
    pub typing_users: HashMap<String, Vec<(String, String, Instant)>>,
    pub read_state: ReadStateTracker,

    // Active navigation
    pub selected_guild_id: Option<String>,
    pub selected_channel_id: Option<String>,
    pub main_view: MainView,
    pub friends_filter: FriendsFilter,
    pub collapsed_categories: HashSet<String>,
    pub show_member_list: bool,
    pub scroll_to_bottom: bool,

    // Composer
    pub composer_text: String,
    pub replying_to: Option<(String, String)>, // (msg_id, author_name)
    pub reply_ping: bool,
    pub editing_msg: Option<(String, String)>, // (msg_id, original_content)
    pub pending_attachment: Option<PathBuf>,
    pub last_typing_sent: Option<Instant>,

    // Popouts & Panels
    pub active_profile: Option<DiscordProfile>,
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
            login_tab: LoginTab::QrCode,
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
            qr_status: "Connecting to Discord QR auth...".to_string(),

            gateway_status: "Offline".to_string(),
            ram: MemoryStats::default(),
            call_window_open: false,
            call_label: String::new(),
            call_started_at: None,

            self_user: None,
            self_status: PresenceStatus::Online,
            guilds: Vec::new(),
            dm_channels: Vec::new(),
            relationships: Vec::new(),
            users: HashMap::new(),
            presences: HashMap::new(),
            messages: HashMap::new(),
            loading_channels: HashSet::new(),
            member_lists: HashMap::new(),
            typing_users: HashMap::new(),
            read_state: ReadStateTracker::default(),

            selected_guild_id: None,
            selected_channel_id: None,
            main_view: MainView::Chat,
            friends_filter: FriendsFilter::Online,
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
            if let Some(c) = g.channels.iter().find(|c| c.id == cid) {
                return Some(c);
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

/// Renders one complete frame of BuffCord and returns any triggered user actions.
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
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    let mut actions = Vec::new();
    state.theme.apply_to_egui(ctx);

    // Expire stale typing indicators (>8s) and banner notices (>4s)
    let now = Instant::now();
    for entries in state.typing_users.values_mut() {
        entries.retain(|(_, _, t)| now.duration_since(*t) < Duration::from_secs(8));
    }
    if let Some((_, t)) = &state.banner_notice {
        if now.duration_since(*t) > Duration::from_secs(4) {
            state.banner_notice = None;
        }
    }

    // Keyboard shortcuts: Ctrl+Shift+B -> BuffCord Settings, Esc -> close popouts
    ctx.input(|inp| {
        if inp.key_pressed(Key::Escape) {
            if state.show_settings {
                state.show_settings = false;
            } else if state.active_profile.is_some() {
                state.active_profile = None;
            } else if state.show_account_menu {
                state.show_account_menu = false;
            } else if state.show_status_menu {
                state.show_status_menu = false;
            } else if state.show_pins {
                state.show_pins = false;
            } else if state.show_search_results {
                state.show_search_results = false;
            } else if state.replying_to.is_some() {
                state.replying_to = None;
            } else if state.editing_msg.is_some() {
                state.editing_msg = None;
                state.composer_text.clear();
            }
        }
        if inp.modifiers.ctrl && inp.modifiers.shift && inp.key_pressed(Key::B) {
            state.show_settings = !state.show_settings;
        }
    });

    if state.show_login {
        render_login_screen(ctx, state, accounts, &mut actions);
        return actions;
    }

    let theme = state.theme.clone();

    // 1. Top Native BuffCord Bar (34px — zero emojis, live RAM, Account Switcher, Strip, Settings)
    egui::TopBottomPanel::top("bc_top_bar")
        .exact_height(34.0)
        .frame(
            Frame::NONE
                .fill(theme.bg_tertiary)
                .inner_margin(Margin::symmetric(10, 4)),
        )
        .show(ctx, |ui| {
            render_top_bar(ui, state, accounts, images, rt, on_image, &theme, &mut actions);
        });

    // 2. Leftmost Server Rail (68px)
    egui::SidePanel::left("bc_server_rail")
        .exact_width(68.0)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(theme.bg_tertiary)
                .inner_margin(Margin::symmetric(6, 6)),
        )
        .show(ctx, |ui| {
            render_server_rail(ui, state, images, rt, on_image, &theme, &mut actions);
        });

    // 3. Channel / DM Sidebar (238px)
    egui::SidePanel::left("bc_channel_sidebar")
        .exact_width(238.0)
        .resizable(false)
        .frame(Frame::NONE.fill(theme.bg_secondary))
        .show(ctx, |ui| {
            render_channel_sidebar(ui, state, config, images, rt, on_image, &theme, &mut actions);
        });

    // 4. Right Member List (232px when in a Guild & toggled ON)
    if state.main_view == MainView::Chat && state.selected_guild_id.is_some() && state.show_member_list {
        egui::SidePanel::right("bc_member_list")
            .exact_width(232.0)
            .resizable(false)
            .frame(
                Frame::NONE
                    .fill(theme.bg_secondary)
                    .inner_margin(Margin::symmetric(8, 10)),
            )
            .show(ctx, |ui| {
                render_member_list(ui, state, images, rt, on_image, &theme, &mut actions);
            });
    }

    // 5. Center Main Area (Chat / Friends / Quests)
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(theme.bg_primary))
        .show(ctx, |ui| match state.main_view {
            MainView::Chat => {
                render_chat_panel(ui, state, config, images, rt, on_image, &theme, &mut actions);
            }
            MainView::Friends => {
                render_friends_panel(ui, state, images, rt, on_image, &theme, &mut actions);
            }
            MainView::Quests => {
                render_quests_panel(ui, state, &theme, &mut actions);
            }
        });

    // 6. Floating Popouts (Account Switcher, Status Menu, Profile Card, Pins, Search, Settings Modal)
    if state.show_account_menu {
        render_account_menu(ctx, state, accounts, &theme, &mut actions);
    }
    if state.show_status_menu {
        render_status_menu(ctx, state, &theme, &mut actions);
    }
    if state.active_profile.is_some() {
        render_profile_card(ctx, state, images, rt, on_image, &theme, &mut actions);
    }
    if state.show_pins {
        render_pins_window(ctx, state, &theme, &mut actions);
    }
    if state.show_search_results {
        render_search_window(ctx, state, &theme, &mut actions);
    }
    if state.show_settings {
        render_settings_modal(ctx, state, config, accounts, &theme, &mut actions);
    }

    actions
}

#[allow(clippy::too_many_arguments)]
fn render_top_bar<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    accounts: &AccountStore,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    ui.horizontal_centered(|ui| {
        // Brand mark
        let (logo_rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
        paint_icon(ui.painter(), logo_rect, VectorIcon::Lightning, theme.accent);
        ui.add_space(4.0);

        // Account Switcher trigger
        let active_name: String = state
            .self_user
            .as_ref()
            .map(|u| u.display_name().to_string())
            .or_else(|| accounts.active_account().map(crate::accounts::AccountEntry::display_name))
            .unwrap_or_else(|| "Account".to_string());

        let av_tex = state
            .self_user
            .as_ref()
            .and_then(|u| u.avatar_url(32))
            .and_then(|url| images.get_or_request(&url, ImageKind::Avatar, rt, on_image.clone()));
        let seed = state
            .self_user
            .as_ref()
            .map(|u| u.id.as_str())
            .unwrap_or("0");
        let init: String = active_name.chars().take(1).collect::<String>().to_uppercase();

        let btn_resp = Frame::NONE
            .fill(if state.show_account_menu {
                theme.bg_modifier_selected
            } else {
                Color32::TRANSPARENT
            })
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let _ = paint_avatar(ui, 18.0, av_tex, seed, &init, None, theme);
                    ui.label(
                        RichText::new(&active_name)
                            .size(12.5)
                            .strong()
                            .color(theme.text_header),
                    );
                    ui.label(RichText::new("v").size(10.0).color(theme.text_muted));
                });
            })
            .response
            .interact(Sense::click());
        if btn_resp.clicked() {
            state.show_account_menu = !state.show_account_menu;
        }

        ui.add_space(6.0);

        // Live Total RAM Readout (matches Task Manager!)
        let ram_text = format!("{} MB", state.ram.total_mb);
        let ram_color = if state.ram.total_mb <= 50 {
            theme.green
        } else if state.ram.total_mb <= 120 {
            theme.yellow
        } else {
            theme.text_muted
        };
        Frame::NONE
            .fill(theme.bg_secondary)
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(7, 2))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(ram_text)
                        .size(11.5)
                        .strong()
                        .color(ram_color),
                );
            })
            .response
            .on_hover_text(format!(
                "Live Total RAM: {} MB across {} process(es)\nPure-Rust Core: {} MB | On-Demand Call WebView: {} MB",
                state.ram.total_mb, state.ram.process_count, state.ram.host_mb, state.ram.webview_mb
            ));

        ui.add_space(4.0);
        ui.label(
            RichText::new(&state.gateway_status)
                .size(11.0)
                .color(if state.gateway_status == "Connected" {
                    theme.text_muted
                } else {
                    theme.yellow
                }),
        );

        // Center title & banner notice
        if let Some((notice, _)) = &state.banner_notice {
            ui.add_space(12.0);
            ui.label(RichText::new(notice).size(12.0).color(theme.accent));
        }

        // Right-aligned controls
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(
                ui,
                VectorIcon::Gear,
                26.0,
                state.show_settings,
                "BuffCord Settings (Ctrl+Shift+B)",
                theme,
            )
            .clicked()
            {
                state.show_settings = !state.show_settings;
            }
            if icon_button(
                ui,
                VectorIcon::Power,
                26.0,
                false,
                "Strip to Game Mode now (~5-10 MB RAM, instant resume)",
                theme,
            )
            .clicked()
            {
                actions.push(UiAction::StripNow);
            }
            if icon_button(
                ui,
                VectorIcon::Quest,
                26.0,
                state.main_view == MainView::Quests,
                "Discord Quests",
                theme,
            )
            .clicked()
            {
                state.main_view = MainView::Quests;
                actions.push(UiAction::LoadQuests);
            }

            if state.call_window_open {
                let elapsed = state
                    .call_started_at
                    .map(|t| {
                        let s = t.elapsed().as_secs();
                        format!(" {:02}:{:02}", s / 60, s % 60)
                    })
                    .unwrap_or_default();
                let resp = Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(0x23, 0xA5, 0x5A, 0x35))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("Call-Safe: {}{elapsed}  [End]", state.call_label))
                                .size(11.5)
                                .strong()
                                .color(theme.green),
                        );
                    })
                    .response
                    .interact(Sense::click());
                if resp.clicked() {
                    actions.push(UiAction::CloseCallWindow);
                }
            }
        });
    });
}

fn render_server_rail<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    ScrollArea::vertical()
        .id_salt("bc_guild_scroll")
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                // Home / Direct Messages button
                let dm_active = state.selected_guild_id.is_none();
                let (rect, resp) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::click());
                let fill = if dm_active || resp.hovered() {
                    theme.accent
                } else {
                    theme.bg_primary
                };
                let radius = if dm_active || resp.hovered() { 14 } else { 23 };
                ui.painter().rect_filled(rect, CornerRadius::same(radius), fill);
                paint_icon(ui.painter(), rect.shrink(11.0), VectorIcon::Lightning, Color32::WHITE);
                if dm_active {
                    let pill = egui::Rect::from_min_size(pos2(rect.min.x - 8.0, rect.min.y + 8.0), vec2(4.0, 30.0));
                    ui.painter().rect_filled(pill, CornerRadius::same(2), Color32::WHITE);
                }
                if resp.on_hover_text("Direct Messages & Friends").clicked() {
                    state.selected_guild_id = None;
                    if state.selected_channel_id.is_none() {
                        state.main_view = MainView::Friends;
                    }
                }

                ui.add_space(6.0);
                let (sep, _) = ui.allocate_exact_size(vec2(32.0, 2.0), Sense::hover());
                ui.painter()
                    .rect_filled(sep, CornerRadius::same(1), theme.border_subtle);
                ui.add_space(6.0);

                // Guild Icons
                let guild_ids_info: Vec<(String, String, Option<String>, String, u32, bool)> = state
                    .guilds
                    .iter()
                    .map(|g| {
                        let mentions: u32 = g
                            .channels
                            .iter()
                            .filter_map(|c| state.read_state.mention_counts.get(&c.id))
                            .sum();
                        let unread = g
                            .channels
                            .iter()
                            .any(|c| state.read_state.unread_channels.contains(&c.id));
                        (
                            g.id.clone(),
                            g.name.clone(),
                            g.icon_url(),
                            g.initials(),
                            mentions,
                            unread,
                        )
                    })
                    .collect();

                for (gid, name, icon_url, initials, mentions, unread) in guild_ids_info {
                    let active = state.selected_guild_id.as_deref() == Some(gid.as_str());
                    let (rect, resp) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::click());
                    let hovered = resp.hovered();
                    let radius = if active || hovered { 14 } else { 23 };

                    let tex = icon_url.as_deref().and_then(|u| {
                        images.get_or_request(u, ImageKind::ServerIcon, rt, on_image.clone())
                    });

                    if let Some(t) = tex {
                        ui.painter().image(
                            t.id(),
                            rect,
                            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        let bg = if active || hovered {
                            theme.accent
                        } else {
                            theme.bg_primary
                        };
                        ui.painter().rect_filled(rect, CornerRadius::same(radius), bg);
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            &initials,
                            FontId::proportional(14.0),
                            Color32::WHITE,
                        );
                    }

                    // Active / unread pill on left edge
                    if active {
                        let pill = egui::Rect::from_min_size(
                            pos2(rect.min.x - 8.0, rect.min.y + 6.0),
                            vec2(4.0, 34.0),
                        );
                        ui.painter().rect_filled(pill, CornerRadius::same(2), Color32::WHITE);
                    } else if unread || mentions > 0 {
                        let pill = egui::Rect::from_min_size(
                            pos2(rect.min.x - 8.0, rect.center().y - 4.0),
                            vec2(4.0, 8.0),
                        );
                        ui.painter().rect_filled(pill, CornerRadius::same(2), Color32::WHITE);
                    }

                    // Red mention badge
                    if mentions > 0 {
                        let badge = egui::Rect::from_center_size(
                            pos2(rect.max.x - 4.0, rect.max.y - 4.0),
                            vec2(18.0, 16.0),
                        );
                        ui.painter()
                            .rect_filled(badge.expand(2.0), CornerRadius::same(8), theme.bg_tertiary);
                        ui.painter().rect_filled(badge, CornerRadius::same(7), theme.red);
                        ui.painter().text(
                            badge.center(),
                            Align2::CENTER_CENTER,
                            if mentions > 99 { "99+".to_string() } else { mentions.to_string() },
                            FontId::proportional(10.0),
                            Color32::WHITE,
                        );
                    }

                    if resp.on_hover_text(&name).clicked() {
                        state.selected_guild_id = Some(gid.clone());
                        state.main_view = MainView::Chat;
                        // Pick first text channel in guild immediately
                        if let Some(g) = state.guilds.iter().find(|x| x.id == gid) {
                            if let Some(first_ch) = g.channels.iter().find(|c| c.is_text_like()) {
                                let cid = first_ch.id.clone();
                                state.selected_channel_id = Some(cid.clone());
                                state.scroll_to_bottom = true;
                                actions.push(UiAction::SelectChannel {
                                    guild_id: Some(gid),
                                    channel_id: cid,
                                });
                            }
                        }
                    }
                    ui.add_space(6.0);
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn render_channel_sidebar<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    let total_rect = ui.available_rect_before_wrap();
    let user_panel_h = 54.0;

    // Top scrollable channels / DMs list
    let list_h = (total_rect.height() - user_panel_h).max(60.0);
    ui.allocate_ui(vec2(total_rect.width(), list_h), |ui| {
        if let Some(gid) = state.selected_guild_id.clone() {
            render_guild_channels(ui, state, config, &gid, theme, actions);
        } else {
            render_dm_sidebar(ui, state, config, images, rt, on_image, theme, actions);
        }
    });

    // Bottom User Panel (fixed 54px, Discord #232428)
    Frame::NONE
        .fill(theme.bg_user_panel)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_height(user_panel_h - 16.0);
            ui.horizontal_centered(|ui| {
                let (uid, dname, uname, av_url) = state
                    .self_user
                    .as_ref()
                    .map(|u| {
                        (
                            u.id.clone(),
                            u.display_name().to_string(),
                            u.username.clone(),
                            u.avatar_url(64),
                        )
                    })
                    .unwrap_or_else(|| {
                        ("0".to_string(), "BuffCord".to_string(), "offline".to_string(), None)
                    });
                let init: String = dname.chars().take(1).collect::<String>().to_uppercase();
                let tex = av_url.as_deref().and_then(|u| {
                    images.get_or_request(u, ImageKind::Avatar, rt, on_image.clone())
                });
                let av_resp = paint_avatar(
                    ui,
                    34.0,
                    tex,
                    &uid,
                    &init,
                    Some((state.self_status, theme.bg_user_panel)),
                    theme,
                );
                if av_resp
                    .on_hover_text(format!("Status: {} (click to change)", state.self_status.label()))
                    .clicked()
                {
                    state.show_status_menu = !state.show_status_menu;
                }

                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(
                        RichText::new(truncate_str(&dname, 16))
                            .size(13.0)
                            .strong()
                            .color(theme.text_header),
                    );
                    ui.label(
                        RichText::new(format!("@{}", truncate_str(&uname, 16)))
                            .size(11.0)
                            .color(theme.text_muted),
                    );
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, VectorIcon::Gear, 28.0, state.show_settings, "Settings", theme)
                        .clicked()
                    {
                        state.show_settings = !state.show_settings;
                    }
                });
            });
        });
}

struct DmRow {
    cid: String,
    name: String,
    av_url: Option<String>,
    init: String,
    peer_id: Option<String>,
    mentions: u32,
    unread: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_dm_sidebar<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    Frame::NONE
        .inner_margin(Margin::symmetric(10, 10))
        .show(ui, |ui| {
            ui.label(
                RichText::new("Direct Messages")
                    .size(14.5)
                    .strong()
                    .color(theme.text_header),
            );
        });
    ui.separator();

    ScrollArea::vertical()
        .id_salt("bc_dm_list")
        .show(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
                // Friends tab button
                let f_active = state.main_view == MainView::Friends;
                if sidebar_nav_row(ui, "Friends", VectorIcon::Users, f_active, theme).clicked() {
                    state.main_view = MainView::Friends;
                }
                let q_active = state.main_view == MainView::Quests;
                if sidebar_nav_row(ui, "Quests", VectorIcon::Quest, q_active, theme).clicked() {
                    state.main_view = MainView::Quests;
                    actions.push(UiAction::LoadQuests);
                }

                ui.add_space(10.0);
                ui.label(
                    RichText::new("DIRECT MESSAGES")
                        .size(11.0)
                        .strong()
                        .color(theme.text_muted),
                );
                ui.add_space(4.0);

                let turbo = config.is_plugin_enabled("turbo_cache");
                let dms: Vec<DmRow> = state
                    .dm_channels
                    .iter()
                    .map(|c| {
                        let peer = c.recipients.first();
                        let av_url = peer.and_then(|u| u.avatar_url(64));
                        let peer_id = peer.map(|u| u.id.clone());
                        let name = c.display_name();
                        let init: String = name.chars().take(1).collect::<String>().to_uppercase();
                        let mentions = state.read_state.mention_counts.get(&c.id).copied().unwrap_or(0);
                        let unread = state.read_state.unread_channels.contains(&c.id);
                        DmRow {
                            cid: c.id.clone(),
                            name,
                            av_url,
                            init,
                            peer_id,
                            mentions,
                            unread,
                        }
                    })
                    .collect();

                for DmRow {
                    cid,
                    name,
                    av_url,
                    init,
                    peer_id,
                    mentions,
                    unread,
                } in dms
                {
                    let selected = state.main_view == MainView::Chat
                        && state.selected_channel_id.as_deref() == Some(cid.as_str());
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                    let hovered = resp.hovered();
                    if selected || hovered {
                        let fill = if selected {
                            theme.bg_modifier_selected
                        } else {
                            theme.bg_modifier_hover
                        };
                        ui.painter().rect_filled(rect, CornerRadius::same(5), fill);
                    }

                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 4.0))));
                    child.horizontal_centered(|ui| {
                        let tex = av_url.as_deref().and_then(|u| {
                            images.get_or_request(u, ImageKind::Avatar, rt, on_image.clone())
                        });
                        let st = peer_id
                            .as_deref()
                            .and_then(|id| state.presences.get(id))
                            .map(|p| p.status)
                            .unwrap_or(PresenceStatus::Offline);
                        let seed = peer_id.as_deref().unwrap_or(&cid);
                        let _ = paint_avatar(
                            ui,
                            28.0,
                            tex,
                            seed,
                            &init,
                            Some((st, theme.bg_secondary)),
                            theme,
                        );
                        ui.add_space(6.0);
                        let txt_col = if selected || unread || mentions > 0 {
                            theme.text_header
                        } else {
                            theme.text_muted
                        };
                        ui.label(
                            RichText::new(truncate_str(&name, 20))
                                .size(13.5)
                                .color(txt_col),
                        );
                        if mentions > 0 {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                Frame::NONE
                                    .fill(theme.red)
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(5, 1))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(mentions.to_string())
                                                .size(10.5)
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                    });
                            });
                        }
                    });

                    if hovered && turbo && !state.messages.contains_key(&cid) {
                        actions.push(UiAction::PrefetchChannel(cid.clone()));
                    }
                    if resp.clicked() {
                        state.main_view = MainView::Chat;
                        state.selected_guild_id = None;
                        state.selected_channel_id = Some(cid.clone());
                        state.scroll_to_bottom = true;
                        actions.push(UiAction::SelectChannel {
                            guild_id: None,
                            channel_id: cid,
                        });
                    }
                }
            });
        });
}

fn render_guild_channels(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    gid: &str,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) {
    let Some(guild) = state.guilds.iter().find(|g| g.id == gid).cloned() else {
        return;
    };

    // Server Header
    Frame::NONE
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(truncate_str(&guild.name, 24))
                        .size(14.5)
                        .strong()
                        .color(theme.text_header),
                );
            });
        });
    ui.separator();

    let turbo = config.is_plugin_enabled("turbo_cache");

    // Group channels by category
    let mut categories: Vec<&DiscordChannel> = guild.channels.iter().filter(|c| c.is_category()).collect();
    categories.sort_by_key(|c| c.position);

    let mut uncategorized: Vec<&DiscordChannel> = guild
        .channels
        .iter()
        .filter(|c| !c.is_category() && c.parent_id.is_none())
        .collect();
    uncategorized.sort_by_key(|c| c.position);

    ScrollArea::vertical()
        .id_salt(("bc_guild_channels", gid))
        .show(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
                for ch in uncategorized {
                    render_single_channel_row(ui, state, &guild, ch, turbo, theme, actions);
                }

                for cat in categories {
                    let collapsed = state.collapsed_categories.contains(&cat.id);
                    ui.add_space(8.0);
                    let arrow = if collapsed { ">" } else { "v" };
                    let cat_resp = ui
                        .add(
                            egui::Label::new(
                                RichText::new(format!("{arrow} {}", cat.name.to_uppercase()))
                                    .size(11.0)
                                    .strong()
                                    .color(theme.text_muted),
                            )
                            .sense(Sense::click()),
                        );
                    if cat_resp.clicked() {
                        if collapsed {
                            state.collapsed_categories.remove(&cat.id);
                        } else {
                            state.collapsed_categories.insert(cat.id.clone());
                        }
                    }

                    if !collapsed {
                        let mut children: Vec<&DiscordChannel> = guild
                            .channels
                            .iter()
                            .filter(|c| !c.is_category() && c.parent_id.as_deref() == Some(&cat.id))
                            .collect();
                        children.sort_by_key(|c| (c.is_voice_like(), c.position));
                        for ch in children {
                            render_single_channel_row(ui, state, &guild, ch, turbo, theme, actions);
                        }
                    }
                }
            });
        });
}

fn render_single_channel_row(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    guild: &DiscordGuild,
    ch: &DiscordChannel,
    turbo: bool,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) {
    let selected = state.main_view == MainView::Chat
        && state.selected_channel_id.as_deref() == Some(ch.id.as_str());
    let unread = state.read_state.unread_channels.contains(&ch.id);
    let mentions = state.read_state.mention_counts.get(&ch.id).copied().unwrap_or(0);

    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let hovered = resp.hovered();
    if selected || hovered {
        let fill = if selected {
            theme.bg_modifier_selected
        } else {
            theme.bg_modifier_hover
        };
        ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    }

    if unread && !selected {
        let dot = egui::Rect::from_center_size(pos2(rect.min.x - 4.0, rect.center().y), vec2(4.0, 8.0));
        ui.painter().rect_filled(dot, CornerRadius::same(2), Color32::WHITE);
    }

    let icon_rect = egui::Rect::from_min_size(pos2(rect.min.x + 8.0, rect.center().y - 7.5), vec2(15.0, 15.0));
    let icon_kind = if ch.is_voice_like() {
        VectorIcon::Speaker
    } else {
        VectorIcon::Hash
    };
    let text_col = if selected || unread || mentions > 0 {
        theme.text_header
    } else if hovered {
        theme.text_normal
    } else {
        theme.text_muted
    };
    paint_icon(ui.painter(), icon_rect, icon_kind, theme.text_muted);

    ui.painter().text(
        pos2(icon_rect.max.x + 6.0, rect.center().y),
        Align2::LEFT_CENTER,
        truncate_str(&ch.display_name(), 22),
        FontId::proportional(13.5),
        text_col,
    );

    if mentions > 0 {
        let badge = egui::Rect::from_center_size(pos2(rect.max.x - 14.0, rect.center().y), vec2(18.0, 16.0));
        ui.painter().rect_filled(badge, CornerRadius::same(8), theme.red);
        ui.painter().text(
            badge.center(),
            Align2::CENTER_CENTER,
            mentions.to_string(),
            FontId::proportional(10.5),
            Color32::WHITE,
        );
    }

    if ch.is_voice_like() {
        if resp
            .on_hover_text("Click to join Voice / Video / Screen Share (on-demand Call Window)")
            .clicked()
        {
            actions.push(UiAction::OpenCallWindow {
                guild_id: Some(guild.id.clone()),
                channel_id: ch.id.clone(),
                label: ch.display_name(),
            });
        }
        // Show connected voice participants cleanly below the voice channel
        if let Some(uids) = guild.voice_members.get(&ch.id) {
            for uid in uids {
                let uname = guild
                    .member_nicks
                    .get(uid)
                    .cloned()
                    .or_else(|| state.users.get(uid).map(|u| u.display_name().to_string()))
                    .unwrap_or_else(|| format!("User {}", &uid[..uid.len().min(6)]));
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    let (dot_r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().circle_filled(dot_r.center(), 3.5, theme.green);
                    if ui
                        .add(
                            egui::Label::new(
                                RichText::new(truncate_str(&uname, 20))
                                    .size(12.0)
                                    .color(theme.text_muted),
                            )
                            .sense(Sense::click()),
                        )
                        .clicked()
                    {
                        actions.push(UiAction::OpenUserProfile {
                            user_id: uid.clone(),
                            guild_id: Some(guild.id.clone()),
                        });
                    }
                });
            }
        }
    } else {
        if hovered && turbo && !state.messages.contains_key(&ch.id) {
            actions.push(UiAction::PrefetchChannel(ch.id.clone()));
        }
        if resp.clicked() {
            state.main_view = MainView::Chat;
            state.selected_channel_id = Some(ch.id.clone());
            state.scroll_to_bottom = true;
            actions.push(UiAction::SelectChannel {
                guild_id: Some(guild.id.clone()),
                channel_id: ch.id.clone(),
            });
        }
    }
}

fn sidebar_nav_row(
    ui: &mut Ui,
    label: &str,
    icon: VectorIcon,
    active: bool,
    theme: &BuffCordTheme,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    if active || resp.hovered() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(4),
            if active {
                theme.bg_modifier_selected
            } else {
                theme.bg_modifier_hover
            },
        );
    }
    let ic = egui::Rect::from_min_size(pos2(rect.min.x + 10.0, rect.center().y - 8.0), vec2(16.0, 16.0));
    paint_icon(
        ui.painter(),
        ic,
        icon,
        if active { theme.text_header } else { theme.text_muted },
    );
    ui.painter().text(
        pos2(ic.max.x + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        if active { theme.text_header } else { theme.text_normal },
    );
    resp
}

#[allow(clippy::too_many_arguments)]
fn render_chat_panel<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    config: &BuffCordConfig,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    let Some(channel) = state.current_channel().cloned() else {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(120.0);
                ui.label(
                    RichText::new("BuffCord by Buffer")
                        .size(20.0)
                        .strong()
                        .color(theme.text_header),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Select a server channel or direct message on the left to start chatting.")
                        .size(13.5)
                        .color(theme.text_muted),
                );
            });
        });
        return;
    };

    // Channel Header Bar (44px)
    Frame::NONE
        .fill(theme.bg_primary)
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_min_height(28.0);
            ui.horizontal_centered(|ui| {
                let (ic_r, _) = ui.allocate_exact_size(vec2(17.0, 17.0), Sense::hover());
                paint_icon(
                    ui.painter(),
                    ic_r,
                    if channel.guild_id.is_some() {
                        VectorIcon::Hash
                    } else {
                        VectorIcon::Users
                    },
                    theme.text_muted,
                );
                ui.label(
                    RichText::new(channel.display_name())
                        .size(15.0)
                        .strong()
                        .color(theme.text_header),
                );
                if let Some(topic) = &channel.topic {
                    ui.label(RichText::new("|").color(theme.border_subtle));
                    ui.label(
                        RichText::new(truncate_str(topic, 55))
                            .size(12.5)
                            .color(theme.text_muted),
                    )
                    .on_hover_text(topic);
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Search box
                    let search_resp = ui.add_sized(
                        vec2(150.0, 24.0),
                        TextEdit::singleline(&mut state.search_query)
                            .hint_text("Search")
                            .font(FontId::proportional(12.5)),
                    );
                    if search_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(Key::Enter))
                        && !state.search_query.trim().is_empty()
                    {
                        state.show_search_results = true;
                        state.search_loading = true;
                        actions.push(UiAction::SearchMessages {
                            guild_id: channel.guild_id.clone(),
                            channel_id: channel.id.clone(),
                            query: state.search_query.trim().to_string(),
                        });
                    }

                    if channel.guild_id.is_some()
                        && icon_button(
                            ui,
                            VectorIcon::Users,
                            26.0,
                            state.show_member_list,
                            "Toggle Member List",
                            theme,
                        )
                        .clicked()
                    {
                        state.show_member_list = !state.show_member_list;
                    }

                    if icon_button(
                        ui,
                        VectorIcon::Pin,
                        26.0,
                        state.show_pins,
                        "Pinned Messages",
                        theme,
                    )
                    .clicked()
                    {
                        state.show_pins = !state.show_pins;
                        if state.show_pins {
                            state.pins_loading = true;
                            actions.push(UiAction::LoadPins(channel.id.clone()));
                        }
                    }

                    if icon_button(
                        ui,
                        VectorIcon::VideoCall,
                        26.0,
                        state.call_window_open,
                        "Voice / Video Call & Screen Share (on-demand Call Window)",
                        theme,
                    )
                    .clicked()
                    {
                        actions.push(UiAction::OpenCallWindow {
                            guild_id: channel.guild_id.clone(),
                            channel_id: channel.id.clone(),
                            label: channel.display_name(),
                        });
                    }
                });
            });
        });

    ui.separator();

    // Reserve height for Composer + Typing bar at bottom
    let extra_banner_h = if state.replying_to.is_some() || state.editing_msg.is_some() || state.pending_attachment.is_some() {
        26.0
    } else {
        0.0
    };
    let composer_h = 68.0 + extra_banner_h;
    let feed_h = (ui.available_height() - composer_h).max(100.0);

    // Message List Feed
    let cid = channel.id.clone();
    let guild_roles = state
        .current_guild()
        .map(|g| g.roles.clone())
        .unwrap_or_default();
    let guild_channels = state
        .current_guild()
        .map(|g| g.channels.clone())
        .unwrap_or_default();
    let guild_member_roles = state
        .current_guild()
        .map(|g| g.member_roles.clone())
        .unwrap_or_default();
    let guild_member_nicks = state
        .current_guild()
        .map(|g| g.member_nicks.clone())
        .unwrap_or_default();
    let self_uid = state
        .self_user
        .as_ref()
        .map(|u| u.id.clone())
        .unwrap_or_default();
    let compact = config.is_plugin_enabled("compact_mode");
    let clear_urls = config.is_plugin_enabled("clear_urls");
    let hide_blocked = config.is_plugin_enabled("hide_blocked");
    let blocked: HashSet<String> = state
        .blocked_user_ids()
        .into_iter()
        .map(str::to_string)
        .collect();

    ui.allocate_ui(vec2(ui.available_width(), feed_h), |ui| {
        let mut scroll = ScrollArea::vertical()
            .id_salt(("bc_chat_scroll", &cid))
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        if state.scroll_to_bottom {
            scroll = scroll.vertical_scroll_offset(f32::MAX);
            state.scroll_to_bottom = false;
        }

        scroll.show(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                let msgs = state.messages.get(&cid).cloned().unwrap_or_default();
                let is_loading = state.loading_channels.contains(&cid);

                if !msgs.is_empty() {
                    ui.horizontal(|ui| {
                        if ui
                            .button(RichText::new("Load older messages").size(12.0).color(theme.text_muted))
                            .clicked()
                        {
                            if let Some(first) = msgs.first() {
                                actions.push(UiAction::LoadOlderMessages {
                                    channel_id: cid.clone(),
                                    before_id: first.id.clone(),
                                });
                            }
                        }
                    });
                    ui.add_space(6.0);
                } else if is_loading {
                    ui.label(
                        RichText::new("Loading messages...")
                            .size(13.0)
                            .color(theme.text_muted),
                    );
                } else {
                    ui.label(
                        RichText::new(format!("Welcome to #{}.", channel.display_name()))
                            .size(15.0)
                            .strong()
                            .color(theme.text_header),
                    );
                }

                let mut prev_author: Option<&str> = None;
                let md_ctx = MarkdownContext {
                    users: &state.users,
                    channels: &guild_channels,
                    roles: &guild_roles,
                    theme,
                    clear_urls,
                    deleted: false,
                };

                for msg in &msgs {
                    if hide_blocked && blocked.contains(&msg.author.id) {
                        continue;
                    }
                    let grouped = !compact
                        && prev_author == Some(msg.author.id.as_str())
                        && msg.reply_to.is_none();
                    prev_author = Some(msg.author.id.as_str());

                    let row_bg = if msg.mentions_me {
                        Color32::from_rgba_unmultiplied(0xF0, 0xB2, 0x32, 0x20)
                    } else {
                        Color32::TRANSPARENT
                    };

                    if !grouped {
                        ui.add_space(if compact { 3.0 } else { 9.0 });
                    }

                    Frame::NONE
                        .fill(row_bg)
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(6, if compact { 2 } else { 3 }))
                        .show(ui, |ui| {
                            // Reply preview row
                            if let Some(rp) = &msg.reply_to {
                                ui.horizontal(|ui| {
                                    ui.add_space(46.0);
                                    ui.label(
                                        RichText::new(format!("Replying to {}: {}", rp.author_name, rp.content))
                                            .size(11.5)
                                            .color(theme.text_muted),
                                    );
                                });
                            }

                            ui.horizontal_top(|ui| {
                                // Left 44px avatar column
                                if !grouped {
                                    let av_tex = msg.author.avatar_url(64).and_then(|u| {
                                        images.get_or_request(&u, ImageKind::Avatar, rt, on_image.clone())
                                    });
                                    let init: String = msg
                                        .author
                                        .display_name()
                                        .chars()
                                        .take(1)
                                        .collect::<String>()
                                        .to_uppercase();
                                    let av_resp = paint_avatar(
                                        ui,
                                        38.0,
                                        av_tex,
                                        &msg.author.id,
                                        &init,
                                        None,
                                        theme,
                                    );
                                    if av_resp.on_hover_text("View profile").clicked() {
                                        actions.push(UiAction::OpenUserProfile {
                                            user_id: msg.author.id.clone(),
                                            guild_id: channel.guild_id.clone(),
                                        });
                                    }
                                    ui.add_space(8.0);
                                } else {
                                    ui.add_space(46.0);
                                }

                                // Right message content column
                                ui.vertical(|ui| {
                                    ui.set_min_width((ui.available_width() - 8.0).max(120.0));
                                    if !grouped {
                                        ui.horizontal(|ui| {
                                            let display = guild_member_nicks
                                                .get(&msg.author.id)
                                                .map(String::as_str)
                                                .unwrap_or_else(|| msg.author.display_name());
                                            let name_color = guild_member_roles
                                                .get(&msg.author.id)
                                                .and_then(|rids| {
                                                    rids.iter()
                                                        .filter_map(|rid| guild_roles.get(rid))
                                                        .filter(|r| r.color != 0)
                                                        .max_by_key(|r| r.position)
                                                        .map(|r| rgb_from_u32(r.color))
                                                })
                                                .unwrap_or(theme.text_header);

                                            let name_resp = ui.add(
                                                egui::Label::new(
                                                    RichText::new(display)
                                                        .size(theme.font_size)
                                                        .strong()
                                                        .color(name_color),
                                                )
                                                .sense(Sense::click()),
                                            );
                                            if name_resp.on_hover_text("Open user profile").clicked() {
                                                actions.push(UiAction::OpenUserProfile {
                                                    user_id: msg.author.id.clone(),
                                                    guild_id: channel.guild_id.clone(),
                                                });
                                            }

                                            if msg.author.bot {
                                                Frame::NONE
                                                    .fill(theme.accent)
                                                    .corner_radius(CornerRadius::same(3))
                                                    .inner_margin(Margin::symmetric(4, 1))
                                                    .show(ui, |ui| {
                                                        ui.label(
                                                            RichText::new("APP")
                                                                .size(9.5)
                                                                .strong()
                                                                .color(Color32::WHITE),
                                                        );
                                                    });
                                            }

                                            ui.label(
                                                RichText::new(format_message_timestamp(&msg.timestamp))
                                                    .size(11.0)
                                                    .color(theme.text_muted),
                                            );

                                            if msg.deleted_locally {
                                                ui.label(
                                                    RichText::new("[deleted]")
                                                        .size(11.0)
                                                        .color(theme.red),
                                                );
                                            } else if msg.edited_timestamp.is_some() {
                                                ui.label(
                                                    RichText::new("(edited)")
                                                        .size(11.0)
                                                        .color(theme.text_muted),
                                                );
                                            }

                                            // Inline quick actions on right side of header
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                let is_mine = msg.author.id == self_uid;
                                                if is_mine
                                                    && !msg.deleted_locally
                                                    && icon_button(ui, VectorIcon::Trash, 20.0, false, "Delete", theme)
                                                        .clicked()
                                                {
                                                    actions.push(UiAction::DeleteMessage {
                                                        channel_id: cid.clone(),
                                                        message_id: msg.id.clone(),
                                                    });
                                                }
                                                if is_mine
                                                    && !msg.deleted_locally
                                                    && icon_button(ui, VectorIcon::Edit, 20.0, false, "Edit", theme)
                                                        .clicked()
                                                {
                                                    state.editing_msg =
                                                        Some((msg.id.clone(), msg.content.clone()));
                                                    state.composer_text = msg.content.clone();
                                                    state.replying_to = None;
                                                }
                                                if icon_button(ui, VectorIcon::Reply, 20.0, false, "Reply", theme)
                                                    .clicked()
                                                {
                                                    state.replying_to = Some((
                                                        msg.id.clone(),
                                                        msg.author.display_name().to_string(),
                                                    ));
                                                    state.reply_ping =
                                                        !config.is_plugin_enabled("no_reply_mention");
                                                    state.editing_msg = None;
                                                }
                                            });
                                        });
                                    }

                                    // Message body markdown
                                    let row_md_ctx = MarkdownContext {
                                        deleted: msg.deleted_locally,
                                        ..md_ctx
                                    };
                                    if let Some(click) = render_markdown(
                                        ui,
                                        &msg.content,
                                        &row_md_ctx,
                                        images,
                                        rt,
                                        on_image,
                                    ) {
                                        match click {
                                            MarkdownClick::OpenUrl(u) => {
                                                actions.push(UiAction::OpenUrl(u));
                                            }
                                            MarkdownClick::OpenUserProfile(uid) => {
                                                actions.push(UiAction::OpenUserProfile {
                                                    user_id: uid,
                                                    guild_id: channel.guild_id.clone(),
                                                });
                                            }
                                            MarkdownClick::JumpChannel(target_cid) => {
                                                state.selected_channel_id = Some(target_cid.clone());
                                                state.scroll_to_bottom = true;
                                                actions.push(UiAction::SelectChannel {
                                                    guild_id: channel.guild_id.clone(),
                                                    channel_id: target_cid,
                                                });
                                            }
                                        }
                                    }

                                    // Attachments
                                    for att in &msg.attachments {
                                        if att.is_image() {
                                            let src = if !att.proxy_url.is_empty() {
                                                att.proxy_url.as_str()
                                            } else {
                                                att.url.as_str()
                                            };
                                            if let Some(tex) = images.get_or_request(
                                                src,
                                                ImageKind::Attachment,
                                                rt,
                                                on_image.clone(),
                                            ) {
                                                let sz = tex.size_vec2();
                                                let scale = (320.0 / sz.x.max(1.0))
                                                    .min(220.0 / sz.y.max(1.0))
                                                    .min(1.0);
                                                let resp = ui.add(
                                                    egui::Image::new((tex.id(), sz * scale))
                                                        .corner_radius(CornerRadius::same(6))
                                                        .sense(Sense::click()),
                                                );
                                                if resp.on_hover_text("Open image in browser").clicked() {
                                                    actions.push(UiAction::OpenUrl(att.url.clone()));
                                                }
                                            } else {
                                                ui.label(
                                                    RichText::new(format!("[Image: {}]", att.filename))
                                                        .size(12.0)
                                                        .color(theme.text_muted),
                                                );
                                            }
                                        } else {
                                            let kb = (att.size / 1024).max(1);
                                            if ui
                                                .link(format!("Attachment: {} ({kb} KB)", att.filename))
                                                .clicked()
                                            {
                                                actions.push(UiAction::OpenUrl(att.url.clone()));
                                            }
                                        }
                                    }

                                    // Embeds
                                    for emb in &msg.embeds {
                                        let bar_col = emb
                                            .color
                                            .map(rgb_from_u32)
                                            .unwrap_or(theme.accent);
                                        Frame::NONE
                                            .fill(theme.bg_secondary)
                                            .corner_radius(CornerRadius::same(5))
                                            .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                                            .inner_margin(Margin::symmetric(10, 8))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    let (bar, _) = ui.allocate_exact_size(
                                                        vec2(3.0, 24.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().rect_filled(
                                                        bar,
                                                        CornerRadius::same(2),
                                                        bar_col,
                                                    );
                                                    ui.vertical(|ui| {
                                                        if let Some(a) = &emb.author_name {
                                                            ui.label(
                                                                RichText::new(a)
                                                                    .size(11.5)
                                                                    .strong()
                                                                    .color(theme.text_header),
                                                            );
                                                        }
                                                        if let Some(t) = &emb.title {
                                                            let lbl = ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(t)
                                                                        .size(13.5)
                                                                        .strong()
                                                                        .color(if emb.url.is_some() {
                                                                            theme.text_link
                                                                        } else {
                                                                            theme.text_header
                                                                        }),
                                                                )
                                                                .sense(Sense::click()),
                                                            );
                                                            if lbl.clicked() {
                                                                if let Some(u) = &emb.url {
                                                                    actions.push(UiAction::OpenUrl(u.clone()));
                                                                }
                                                            }
                                                        }
                                                        if let Some(desc) = &emb.description {
                                                            ui.label(
                                                                RichText::new(desc)
                                                                    .size(12.5)
                                                                    .color(theme.text_normal),
                                                            );
                                                        }
                                                        for fld in &emb.fields {
                                                            ui.add_space(2.0);
                                                            ui.label(
                                                                RichText::new(&fld.name)
                                                                    .size(12.0)
                                                                    .strong()
                                                                    .color(theme.text_header),
                                                            );
                                                            ui.label(
                                                                RichText::new(&fld.value)
                                                                    .size(12.0)
                                                                    .color(theme.text_normal),
                                                            );
                                                        }
                                                        if let Some(ft) = &emb.footer_text {
                                                            ui.add_space(2.0);
                                                            ui.label(
                                                                RichText::new(ft)
                                                                    .size(11.0)
                                                                    .color(theme.text_muted),
                                                            );
                                                        }
                                                    });
                                                });
                                            });
                                    }

                                    // Reactions
                                    if !msg.reactions.is_empty() {
                                        ui.add_space(2.0);
                                        ui.horizontal_wrapped(|ui| {
                                            for react in &msg.reactions {
                                                let fill = if react.me {
                                                    theme.mention_bg
                                                } else {
                                                    theme.bg_secondary
                                                };
                                                let stroke = if react.me {
                                                    Stroke::new(1.0_f32, theme.accent)
                                                } else {
                                                    Stroke::new(1.0_f32, theme.border_subtle)
                                                };
                                                let r = Frame::NONE
                                                    .fill(fill)
                                                    .stroke(stroke)
                                                    .corner_radius(CornerRadius::same(6))
                                                    .inner_margin(Margin::symmetric(7, 2))
                                                    .show(ui, |ui| {
                                                        ui.label(
                                                            RichText::new(format!(
                                                                "{} {}",
                                                                react.emoji_name, react.count
                                                            ))
                                                            .size(12.0)
                                                            .color(theme.text_header),
                                                        );
                                                    })
                                                    .response
                                                    .interact(Sense::click());
                                                if r.clicked() {
                                                    actions.push(UiAction::ToggleReaction {
                                                        channel_id: cid.clone(),
                                                        message_id: msg.id.clone(),
                                                        emoji_key: react.api_key(),
                                                        add: !react.me,
                                                    });
                                                }
                                            }
                                        });
                                    }
                                });
                            });
                        });
                }
            });
        });
    });

    // Bottom Composer Area
    Frame::NONE
        .fill(theme.bg_primary)
        .inner_margin(Margin::symmetric(14, 4))
        .show(ui, |ui| {
            // Typing indicator
            if let Some(typers) = state.typing_users.get(&cid) {
                if !typers.is_empty() {
                    let names: Vec<&str> = typers.iter().map(|(_, n, _)| n.as_str()).take(3).collect();
                    let verb = if names.len() == 1 { "is" } else { "are" };
                    ui.label(
                        RichText::new(format!("{} {verb} typing...", names.join(", ")))
                            .size(11.5)
                            .color(theme.text_muted),
                    );
                }
            }

            // Reply / Edit / Attachment bar
            if let Some((_, author_name)) = state.replying_to.clone() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Replying to {author_name}"))
                            .size(12.0)
                            .color(theme.text_muted),
                    );
                    let ping_label = if state.reply_ping { "@ON" } else { "@OFF" };
                    if ui
                        .button(
                            RichText::new(ping_label)
                                .size(11.0)
                                .color(if state.reply_ping { theme.accent } else { theme.text_muted }),
                        )
                        .clicked()
                    {
                        state.reply_ping = !state.reply_ping;
                    }
                    if ui.button(RichText::new("Cancel").size(11.0)).clicked() {
                        state.replying_to = None;
                    }
                });
            } else if state.editing_msg.is_some() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Editing message").size(12.0).color(theme.accent));
                    if ui.button(RichText::new("Cancel").size(11.0)).clicked() {
                        state.editing_msg = None;
                        state.composer_text.clear();
                    }
                });
            }
            if let Some(att_path) = state.pending_attachment.clone() {
                ui.horizontal(|ui| {
                    let fname = att_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file");
                    ui.label(
                        RichText::new(format!("Attached: {fname}"))
                            .size(12.0)
                            .color(theme.green),
                    );
                    if ui.button(RichText::new("Remove").size(11.0)).clicked() {
                        state.pending_attachment = None;
                    }
                });
            }

            // Rounded Discord Message Composer Pill
            Frame::NONE
                .fill(theme.bg_composer)
                .corner_radius(CornerRadius::same(theme.corner_radius as u8))
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if icon_button(
                            ui,
                            VectorIcon::Paperclip,
                            28.0,
                            state.pending_attachment.is_some(),
                            "Attach a file or image",
                            theme,
                        )
                        .clicked()
                        {
                            actions.push(UiAction::PickAttachmentFile);
                        }

                        let hint = format!("Message #{}", channel.display_name());
                        let enter_send = ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                        let edit_w = (ui.available_width() - 62.0).max(120.0);
                        let resp = ui.add_sized(
                            vec2(edit_w, 28.0),
                            TextEdit::multiline(&mut state.composer_text)
                                .desired_rows(1)
                                .frame(false)
                                .hint_text(hint)
                                .font(FontId::proportional(theme.font_size)),
                        );

                        if resp.changed() && !config.is_plugin_enabled("silent_typing") {
                            let should_type = state
                                .last_typing_sent
                                .is_none_or(|t| t.elapsed() > Duration::from_secs(7));
                            if should_type && !state.composer_text.is_empty() {
                                state.last_typing_sent = Some(Instant::now());
                                actions.push(UiAction::TriggerTyping(cid.clone()));
                            }
                        }

                        let send_clicked = ui
                            .add_sized(
                                vec2(52.0, 28.0),
                                egui::Button::new(
                                    RichText::new("Send").size(12.5).strong().color(Color32::WHITE),
                                )
                                .fill(theme.accent)
                                .corner_radius(CornerRadius::same(5)),
                            )
                            .clicked();

                        if (resp.has_focus() && enter_send) || send_clicked {
                            let clean = state.composer_text.trim().to_string();
                            if !clean.is_empty() || state.pending_attachment.is_some() {
                                if let Some((edit_id, _)) = state.editing_msg.take() {
                                    actions.push(UiAction::EditMessage {
                                        channel_id: cid.clone(),
                                        message_id: edit_id,
                                        content: clean,
                                    });
                                } else {
                                    let reply_id = state.replying_to.take().map(|(id, _)| id);
                                    let att = state.pending_attachment.take();
                                    actions.push(UiAction::SendMessage {
                                        channel_id: cid.clone(),
                                        content: clean,
                                        reply_to: reply_id,
                                        ping_reply: state.reply_ping,
                                        attachment: att,
                                    });
                                }
                                state.composer_text.clear();
                                state.scroll_to_bottom = true;
                            }
                        }
                    });
                });
        });
}

fn render_member_list<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    let Some(gid) = state.selected_guild_id.clone() else {
        return;
    };
    let guild = state.guilds.iter().find(|g| g.id == gid).cloned();

    ScrollArea::vertical()
        .id_salt(("bc_members", &gid))
        .show(ui, |ui| {
            if let Some(rows) = state.member_lists.get(&gid).cloned() {
                for row in rows {
                    match row {
                        MemberListRow::Group { label, count } => {
                            let resolved_label = guild
                                .as_ref()
                                .and_then(|g| g.roles.get(&label))
                                .map(|r| r.name.to_uppercase())
                                .unwrap_or(label);
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(format!("{resolved_label} - {count}"))
                                    .size(11.0)
                                    .strong()
                                    .color(theme.text_muted),
                            );
                            ui.add_space(3.0);
                        }
                        MemberListRow::Member {
                            user_id,
                            nick,
                            role_color,
                        } => {
                            let u = state.users.get(&user_id).cloned();
                            let dname = nick
                                .or_else(|| guild.as_ref().and_then(|g| g.member_nicks.get(&user_id).cloned()))
                                .or_else(|| u.as_ref().map(|x| x.display_name().to_string()))
                                .unwrap_or_else(|| format!("User {}", &user_id[..user_id.len().min(6)]));
                            let av_url = u.as_ref().and_then(|x| x.avatar_url(64));
                            let color = role_color
                                .or_else(|| guild.as_ref().and_then(|g| g.member_color(&user_id)))
                                .map(rgb_from_u32)
                                .unwrap_or(theme.text_normal);
                            let pres = state.presences.get(&user_id).cloned().unwrap_or_default();

                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                            if resp.hovered() {
                                ui.painter()
                                    .rect_filled(rect, CornerRadius::same(4), theme.bg_modifier_hover);
                            }
                            let mut child = ui.new_child(
                                egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 3.0))),
                            );
                            child.horizontal_centered(|ui| {
                                let tex = av_url.as_deref().and_then(|url| {
                                    images.get_or_request(url, ImageKind::Avatar, rt, on_image.clone())
                                });
                                let init: String = dname.chars().take(1).collect::<String>().to_uppercase();
                                let _ = paint_avatar(
                                    ui,
                                    30.0,
                                    tex,
                                    &user_id,
                                    &init,
                                    Some((pres.status, theme.bg_secondary)),
                                    theme,
                                );
                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    ui.label(
                                        RichText::new(truncate_str(&dname, 19))
                                            .size(13.0)
                                            .color(color),
                                    );
                                    if let Some(cs) = pres.custom_status.or(pres.activity_name) {
                                        ui.label(
                                            RichText::new(truncate_str(&cs, 22))
                                                .size(10.5)
                                                .color(theme.text_muted),
                                        );
                                    }
                                });
                            });

                            if resp.clicked() {
                                actions.push(UiAction::OpenUserProfile {
                                    user_id,
                                    guild_id: Some(gid.clone()),
                                });
                            }
                        }
                    }
                }
            } else {
                // Fallback: display known active authors from current channel until OP 14 SYNC arrives
                ui.label(
                    RichText::new("MEMBERS")
                        .size(11.0)
                        .strong()
                        .color(theme.text_muted),
                );
                ui.add_space(6.0);
                let mut seen = HashSet::new();
                let mut active_users = Vec::new();
                if let Some(cid) = &state.selected_channel_id {
                    if let Some(msgs) = state.messages.get(cid) {
                        for m in msgs.iter().rev() {
                            if seen.insert(m.author.id.clone()) {
                                active_users.push(m.author.clone());
                            }
                            if active_users.len() >= 30 {
                                break;
                            }
                        }
                    }
                }
                for u in active_users {
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                    if resp.hovered() {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(4), theme.bg_modifier_hover);
                    }
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 3.0))));
                    child.horizontal_centered(|ui| {
                        let tex = u.avatar_url(64).and_then(|url| {
                            images.get_or_request(&url, ImageKind::Avatar, rt, on_image.clone())
                        });
                        let init: String = u.display_name().chars().take(1).collect::<String>().to_uppercase();
                        let _ = paint_avatar(ui, 28.0, tex, &u.id, &init, None, theme);
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(truncate_str(u.display_name(), 19))
                                .size(13.0)
                                .color(theme.text_normal),
                        );
                    });
                    if resp.clicked() {
                        actions.push(UiAction::OpenUserProfile {
                            user_id: u.id,
                            guild_id: Some(gid.clone()),
                        });
                    }
                }
            }
        });
}

/// Native Pure-Rust Discord Profile Card Popout — NEVER blank!
fn render_profile_card<F>(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    let Some(profile) = state.active_profile.clone() else {
        return;
    };
    let mut keep_open = true;

    egui::Window::new("User Profile")
        .id(egui::Id::new("bc_profile_card"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .fixed_size(vec2(340.0, 460.0))
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(
            Frame::NONE
                .fill(theme.bg_floating)
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .corner_radius(CornerRadius::same(10)),
        )
        .show(ctx, |ui| {
            // Banner (96px tall)
            let banner_col = profile
                .accent_color
                .map(rgb_from_u32)
                .unwrap_or_else(|| fallback_avatar_color(&profile.user.id));
            let (banner_rect, _) = ui.allocate_exact_size(vec2(340.0, 96.0), Sense::hover());
            let banner_url = profile
                .banner
                .as_deref()
                .map(|h| format!("https://cdn.discordapp.com/banners/{}/{h}.png?size=480", profile.user.id))
                .or_else(|| profile.user.banner_url());

            if let Some(tex) = banner_url.as_deref().and_then(|u| {
                images.get_or_request(u, ImageKind::Banner, rt, on_image.clone())
            }) {
                ui.painter().image(
                    tex.id(),
                    banner_rect,
                    egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                ui.painter().rect_filled(
                    banner_rect,
                    CornerRadius {
                        nw: 10,
                        ne: 10,
                        sw: 0,
                        se: 0,
                    },
                    banner_col,
                );
            }

            // Close button top-right of banner
            let close_rect = egui::Rect::from_min_size(
                pos2(banner_rect.max.x - 32.0, banner_rect.min.y + 8.0),
                vec2(24.0, 24.0),
            );
            let close_resp = ui.interact(close_rect, egui::Id::new("bc_prof_close"), Sense::click());
            ui.painter()
                .circle_filled(close_rect.center(), 12.0, Color32::from_black_alpha(150));
            paint_icon(ui.painter(), close_rect.shrink(6.0), VectorIcon::Close, Color32::WHITE);
            if close_resp.clicked() {
                keep_open = false;
            }

            // Overlapping large circular avatar
            let av_center = pos2(banner_rect.min.x + 52.0, banner_rect.max.y - 2.0);
            ui.painter().circle_filled(av_center, 39.0, theme.bg_floating);
            let av_rect = egui::Rect::from_center_size(av_center, vec2(68.0, 68.0));
            let av_tex = profile.user.avatar_url(128).and_then(|u| {
                images.get_or_request(&u, ImageKind::Avatar, rt, on_image.clone())
            });
            if let Some(t) = av_tex {
                ui.painter().image(
                    t.id(),
                    av_rect,
                    egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                ui.painter()
                    .circle_filled(av_center, 34.0, fallback_avatar_color(&profile.user.id));
                let init: String = profile
                    .user
                    .display_name()
                    .chars()
                    .take(1)
                    .collect::<String>()
                    .to_uppercase();
                ui.painter().text(
                    av_center,
                    Align2::CENTER_CENTER,
                    init,
                    FontId::proportional(26.0),
                    Color32::WHITE,
                );
            }

            // Status dot on avatar
            let pres = state
                .presences
                .get(&profile.user.id)
                .cloned()
                .unwrap_or_default();
            let dot_c = pos2(av_rect.max.x - 8.0, av_rect.max.y - 8.0);
            ui.painter().circle_filled(dot_c, 10.0, theme.bg_floating);
            ui.painter()
                .circle_filled(dot_c, 7.0, status_color(pres.status, theme));

            ui.add_space(42.0);

            ScrollArea::vertical()
                .id_salt("bc_prof_body")
                .max_height(315.0)
                .show(ui, |ui| {
                    Frame::NONE.inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| {
                        // Display name & username
                        let headline = profile
                            .guild_nick
                            .as_deref()
                            .unwrap_or_else(|| profile.user.display_name());
                        ui.label(
                            RichText::new(headline)
                                .size(19.0)
                                .strong()
                                .color(theme.text_header),
                        );
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("@{}", profile.user.username))
                                    .size(13.0)
                                    .color(theme.text_normal),
                            );
                            if !profile.pronouns.is_empty() {
                                ui.label(
                                    RichText::new(format!("- {}", profile.pronouns))
                                        .size(12.5)
                                        .color(theme.text_muted),
                                );
                            }
                        });

                        // Badges
                        let mut badges = profile.user.badges();
                        if profile.premium_since.is_some() {
                            badges.push("Nitro");
                        }
                        if !badges.is_empty() {
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                for b in badges {
                                    Frame::NONE
                                        .fill(theme.bg_secondary)
                                        .corner_radius(CornerRadius::same(4))
                                        .inner_margin(Margin::symmetric(6, 2))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(b).size(11.0).color(theme.accent),
                                            );
                                        });
                                }
                            });
                        }

                        // Custom Status
                        if let Some(cs) = pres.custom_status.or(pres.activity_name) {
                            ui.add_space(6.0);
                            ui.label(RichText::new(cs).size(12.5).color(theme.text_normal));
                        }

                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);

                        // About Me / Bio
                        if !profile.bio.is_empty() {
                            ui.label(
                                RichText::new("ABOUT ME")
                                    .size(11.0)
                                    .strong()
                                    .color(theme.text_muted),
                            );
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(&profile.bio)
                                    .size(13.0)
                                    .color(theme.text_normal),
                            );
                            ui.add_space(8.0);
                        }

                        // Member Since
                        ui.label(
                            RichText::new("MEMBER SINCE")
                                .size(11.0)
                                .strong()
                                .color(theme.text_muted),
                        );
                        ui.add_space(2.0);
                        let created = snowflake_to_date_string(&profile.user.id);
                        ui.label(
                            RichText::new(format!("Discord: {created}"))
                                .size(12.5)
                                .color(theme.text_normal),
                        );
                        if let Some(joined) = &profile.guild_joined_at {
                            ui.label(
                                RichText::new(format!(
                                    "Server: {}",
                                    &joined[..joined.len().min(10)]
                                ))
                                .size(12.5)
                                .color(theme.text_normal),
                            );
                        }

                        // Roles
                        if !profile.guild_roles.is_empty() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("ROLES")
                                    .size(11.0)
                                    .strong()
                                    .color(theme.text_muted),
                            );
                            ui.add_space(3.0);
                            ui.horizontal_wrapped(|ui| {
                                for r in &profile.guild_roles {
                                    let rc = if r.color != 0 {
                                        rgb_from_u32(r.color)
                                    } else {
                                        theme.text_muted
                                    };
                                    Frame::NONE
                                        .fill(theme.bg_secondary)
                                        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                                        .corner_radius(CornerRadius::same(4))
                                        .inner_margin(Margin::symmetric(6, 2))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let (dr, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                                                ui.painter().circle_filled(dr.center(), 4.0, rc);
                                                ui.label(
                                                    RichText::new(&r.name)
                                                        .size(11.5)
                                                        .color(theme.text_normal),
                                                );
                                            });
                                        });
                                }
                            });
                        }

                        // Mutual info
                        if !profile.mutual_guilds.is_empty() || profile.mutual_friends_count > 0 {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!(
                                    "MUTUALS: {} Server(s), {} Friend(s)",
                                    profile.mutual_guilds.len(),
                                    profile.mutual_friends_count
                                ))
                                .size(11.0)
                                .strong()
                                .color(theme.text_muted),
                            );
                        }

                        if profile.loading {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("Syncing extended profile details...")
                                    .size(11.5)
                                    .color(theme.text_muted),
                            );
                        } else if let Some(err) = &profile.error {
                            ui.add_space(4.0);
                            ui.label(RichText::new(err).size(11.0).color(theme.text_muted));
                        }

                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Message").size(13.0).color(Color32::WHITE),
                                    )
                                    .fill(theme.accent)
                                    .corner_radius(CornerRadius::same(4)),
                                )
                                .clicked()
                            {
                                actions.push(UiAction::OpenDmWithUser(profile.user.id.clone()));
                                keep_open = false;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Copy ID").size(12.5).color(theme.text_normal),
                                    )
                                    .fill(theme.bg_secondary)
                                    .corner_radius(CornerRadius::same(4)),
                                )
                                .clicked()
                            {
                                actions.push(UiAction::CopyText(profile.user.id.clone()));
                            }
                        });
                        ui.add_space(10.0);
                    });
                });
        });

    if !keep_open {
        state.active_profile = None;
    }
}

fn render_friends_panel<F>(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    Frame::NONE.inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Friends").size(16.0).strong().color(theme.text_header));
            ui.add_space(12.0);
            for (flt, lbl) in [
                (FriendsFilter::Online, "Online"),
                (FriendsFilter::All, "All"),
                (FriendsFilter::Pending, "Pending"),
                (FriendsFilter::Blocked, "Blocked"),
            ] {
                let sel = state.friends_filter == flt;
                if ui
                    .selectable_label(sel, RichText::new(lbl).size(13.0))
                    .clicked()
                {
                    state.friends_filter = flt;
                }
            }
        });
    });
    ui.separator();

    let rels = state.relationships.clone();
    ScrollArea::vertical().id_salt("bc_friends_scroll").show(ui, |ui| {
        Frame::NONE.inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
            let mut count = 0;
            for r in rels {
                let st = state
                    .presences
                    .get(&r.user.id)
                    .map(|p| p.status)
                    .unwrap_or(PresenceStatus::Offline);
                let show = match state.friends_filter {
                    FriendsFilter::Online => r.kind == 1 && st != PresenceStatus::Offline,
                    FriendsFilter::All => r.kind == 1,
                    FriendsFilter::Pending => r.kind == 3 || r.kind == 4,
                    FriendsFilter::Blocked => r.kind == 2,
                };
                if !show {
                    continue;
                }
                count += 1;
                Frame::NONE
                    .fill(theme.bg_secondary)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let tex = r.user.avatar_url(64).and_then(|u| {
                                images.get_or_request(&u, ImageKind::Avatar, rt, on_image.clone())
                            });
                            let init: String = r.user.display_name().chars().take(1).collect::<String>().to_uppercase();
                            let av = paint_avatar(
                                ui,
                                34.0,
                                tex,
                                &r.user.id,
                                &init,
                                Some((st, theme.bg_secondary)),
                                theme,
                            );
                            if av.clicked() {
                                actions.push(UiAction::OpenUserProfile {
                                    user_id: r.user.id.clone(),
                                    guild_id: None,
                                });
                            }
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(r.user.display_name())
                                        .size(14.0)
                                        .strong()
                                        .color(theme.text_header),
                                );
                                ui.label(
                                    RichText::new(format!("@{} - {}", r.user.username, st.label()))
                                        .size(11.5)
                                        .color(theme.text_muted),
                                );
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if r.kind == 3 && ui.button("Accept").clicked() {
                                    actions.push(UiAction::AcceptFriend(r.user.id.clone()));
                                }
                                if ui.button("Remove").clicked() {
                                    actions.push(UiAction::RemoveRelationship(r.user.id.clone()));
                                }
                                if r.kind == 1 && ui.button("Message").clicked() {
                                    actions.push(UiAction::OpenDmWithUser(r.user.id.clone()));
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }

            if count == 0 {
                ui.label(
                    RichText::new("No users in this filter.")
                        .size(13.5)
                        .color(theme.text_muted),
                );
            }
        });
    });
}

fn render_quests_panel(
    ui: &mut Ui,
    state: &mut BuffCordUiState,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) {
    Frame::NONE.inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Discord Quests").size(16.0).strong().color(theme.text_header));
            if ui.button("Refresh").clicked() {
                state.quests_loading = true;
                actions.push(UiAction::LoadQuests);
            }
        });
    });
    ui.separator();

    ScrollArea::vertical().id_salt("bc_quests_scroll").show(ui, |ui| {
        Frame::NONE.inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
            if state.quests_loading {
                ui.label(RichText::new("Loading active Discord Quests...").color(theme.text_muted));
                return;
            }
            if let Some(err) = &state.quests_error {
                ui.label(RichText::new(err).color(theme.red));
                return;
            }
            if state.quests.is_empty() {
                ui.label(
                    RichText::new("No active Quests available for your account right now.")
                        .size(13.5)
                        .color(theme.text_muted),
                );
                return;
            }
            for q in &state.quests {
                Frame::NONE
                    .fill(theme.bg_secondary)
                    .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&q.title).size(15.0).strong().color(theme.text_header));
                        if !q.game_title.is_empty() {
                            ui.label(
                                RichText::new(format!("Game: {}", q.game_title))
                                    .size(12.5)
                                    .color(theme.text_muted),
                            );
                        }
                        ui.label(
                            RichText::new(format!("Reward: {}", q.reward_name))
                                .size(13.0)
                                .color(theme.accent),
                        );
                        ui.add_space(6.0);
                        let status_lbl = if q.completed {
                            "Completed".to_string()
                        } else if q.enrolled {
                            format!("In Progress ({:.0}%)", q.progress_pct)
                        } else {
                            "Available".to_string()
                        };
                        ui.add(egui::ProgressBar::new(q.progress_pct / 100.0).text(status_lbl));
                    });
                ui.add_space(8.0);
            }
        });
    });
}

fn render_account_menu(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    accounts: &AccountStore,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) {
    egui::Area::new(egui::Id::new("bc_account_dropdown"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(10.0, 36.0))
        .show(ctx, |ui| {
            Frame::NONE
                .fill(theme.bg_floating)
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(240.0);
                    ui.label(
                        RichText::new("ACCOUNTS")
                            .size(11.0)
                            .strong()
                            .color(theme.text_muted),
                    );
                    ui.add_space(4.0);
                    for acc in accounts.public_list() {
                        ui.horizontal(|ui| {
                            let label = if acc.is_active {
                                format!("{} (@{}) [Active]", acc.display_name, acc.username)
                            } else {
                                format!("{} (@{})", acc.display_name, acc.username)
                            };
                            if ui.selectable_label(acc.is_active, label).clicked() {
                                state.show_account_menu = false;
                                if !acc.is_active {
                                    actions.push(UiAction::SwitchAccount(acc.profile_id.clone()));
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(ui, VectorIcon::Close, 20.0, false, "Remove", theme)
                                    .clicked()
                                {
                                    actions.push(UiAction::RemoveAccount(acc.profile_id.clone()));
                                }
                            });
                        });
                    }
                    ui.separator();
                    let reset_armed = ui.input(|i| i.modifiers.ctrl && i.modifiers.shift && i.modifiers.alt)
                        || crate::memory::ctrl_shift_alt_held();
                    if reset_armed {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Factory Reset BuffCord")
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(theme.red),
                            )
                            .on_hover_text(
                                "Ctrl+Shift+Alt held: click to completely factory reset BuffCord and wipe all local data.",
                            )
                            .clicked()
                        {
                            state.show_account_menu = false;
                            actions.push(UiAction::FactoryReset);
                        }
                    } else if ui
                        .button("+ Add Discord Account")
                        .on_hover_text("Add another Discord account (Hold Ctrl+Shift+Alt + click to factory reset BuffCord)")
                        .clicked()
                    {
                        state.show_account_menu = false;
                        actions.push(UiAction::StartAddAccount);
                    }
                });
        });
}

fn render_status_menu(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) {
    egui::Window::new("Set Status")
        .id(egui::Id::new("bc_status_pop"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::LEFT_BOTTOM, vec2(74.0, -58.0))
        .frame(
            Frame::NONE
                .fill(theme.bg_floating)
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(8)),
        )
        .show(ctx, |ui| {
            for st in [
                PresenceStatus::Online,
                PresenceStatus::Idle,
                PresenceStatus::Dnd,
                PresenceStatus::Offline,
            ] {
                let lbl = if st == PresenceStatus::Offline {
                    "Invisible"
                } else {
                    st.label()
                };
                if ui.selectable_label(state.self_status == st, lbl).clicked() {
                    state.self_status = st;
                    state.show_status_menu = false;
                    actions.push(UiAction::SetPresence(st));
                }
            }
        });
}

fn render_pins_window(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    theme: &BuffCordTheme,
    _actions: &mut Vec<UiAction>,
) {
    let mut open = state.show_pins;
    egui::Window::new("Pinned Messages")
        .open(&mut open)
        .default_size(vec2(420.0, 440.0))
        .show(ctx, |ui| {
            if state.pins_loading {
                ui.label(RichText::new("Loading pinned messages...").color(theme.text_muted));
            } else if state.pins_messages.is_empty() {
                ui.label(RichText::new("No pinned messages in this channel.").color(theme.text_muted));
            } else {
                ScrollArea::vertical().show(ui, |ui| {
                    for m in &state.pins_messages {
                        Frame::NONE
                            .fill(theme.bg_secondary)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{}  ({})",
                                        m.author.display_name(),
                                        format_message_timestamp(&m.timestamp)
                                    ))
                                    .size(12.5)
                                    .strong()
                                    .color(theme.text_header),
                                );
                                ui.label(RichText::new(&m.content).size(13.0).color(theme.text_normal));
                            });
                        ui.add_space(6.0);
                    }
                });
            }
        });
    state.show_pins = open;
}

fn render_search_window(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) {
    let mut open = state.show_search_results;
    egui::Window::new(format!("Search: {}", state.search_query))
        .open(&mut open)
        .default_size(vec2(460.0, 460.0))
        .show(ctx, |ui| {
            if state.search_loading {
                ui.label(RichText::new("Searching...").color(theme.text_muted));
            } else if state.search_results.is_empty() {
                ui.label(RichText::new("No messages matched your query.").color(theme.text_muted));
            } else {
                ScrollArea::vertical().show(ui, |ui| {
                    for m in state.search_results.clone() {
                        let r = Frame::NONE
                            .fill(theme.bg_secondary)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{}  ({})",
                                        m.author.display_name(),
                                        format_message_timestamp(&m.timestamp)
                                    ))
                                    .size(12.5)
                                    .strong()
                                    .color(theme.text_header),
                                );
                                ui.label(RichText::new(&m.content).size(13.0).color(theme.text_normal));
                            })
                            .response
                            .interact(Sense::click());
                        if r.clicked() {
                            state.selected_channel_id = Some(m.channel_id.clone());
                            state.main_view = MainView::Chat;
                            actions.push(UiAction::SelectChannel {
                                guild_id: state.selected_guild_id.clone(),
                                channel_id: m.channel_id,
                            });
                        }
                        ui.add_space(6.0);
                    }
                });
            }
        });
    state.show_search_results = open;
}

fn render_settings_modal(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    config: &mut BuffCordConfig,
    accounts: &AccountStore,
    theme: &BuffCordTheme,
    actions: &mut Vec<UiAction>,
) {
    let mut keep_open = true;
    egui::Window::new("BuffCord Settings")
        .id(egui::Id::new("bc_settings_modal"))
        .title_bar(false)
        .resizable(true)
        .collapsible(false)
        .default_size(vec2(820.0, 560.0))
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(
            Frame::NONE
                .fill(theme.bg_primary)
                .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                .corner_radius(CornerRadius::same(8)),
        )
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                // Left sidebar tabs (185px)
                Frame::NONE
                    .fill(theme.bg_secondary)
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(170.0);
                        ui.set_min_height(520.0);
                        ui.label(
                            RichText::new("BUFFCORD")
                                .size(11.0)
                                .strong()
                                .color(theme.text_muted),
                        );
                        ui.add_space(6.0);
                        for (tab, label) in [
                            (SettingsTab::Plugins, "Plugins"),
                            (SettingsTab::GameMode, "Game Mode"),
                            (SettingsTab::Accounts, "Accounts"),
                            (SettingsTab::QuickCss, "QuickCSS"),
                            (SettingsTab::EditProfile, "Edit Profile"),
                            (SettingsTab::About, "About"),
                        ] {
                            let active = state.settings_tab == tab;
                            if ui
                                .add_sized(
                                    vec2(160.0, 30.0),
                                    egui::SelectableLabel::new(
                                        active,
                                        RichText::new(label).size(13.5),
                                    ),
                                )
                                .clicked()
                            {
                                state.settings_tab = tab;
                            }
                        }

                        ui.add_space(210.0);
                        ui.separator();
                        ui.label(
                            RichText::new(format!("BuffCord v{}\nMade by Buffer", state.version))
                                .size(11.0)
                                .color(theme.text_muted),
                        );
                    });

                // Right settings content
                Frame::NONE.inner_margin(Margin::same(18)).show(ui, |ui| {
                    ui.set_min_width(590.0);
                    ui.set_min_height(520.0);

                    ui.horizontal(|ui| {
                        let title = match state.settings_tab {
                            SettingsTab::Plugins => "Plugins (Vencord-Inspired)",
                            SettingsTab::GameMode => "Game Mode Strip & Ping Daemon",
                            SettingsTab::Accounts => "Accounts",
                            SettingsTab::QuickCss => "QuickCSS Theme Engine",
                            SettingsTab::EditProfile => "Edit Discord Profile",
                            SettingsTab::About => "About BuffCord",
                        };
                        ui.label(RichText::new(title).size(18.0).strong().color(theme.text_header));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Close (ESC)").clicked() {
                                keep_open = false;
                            }
                        });
                    });
                    ui.separator();
                    ui.add_space(6.0);

                    ScrollArea::vertical().id_salt("bc_settings_body").show(ui, |ui| {
                        match state.settings_tab {
                            SettingsTab::Plugins => {
                                let mut changed = false;
                                for p in BUILTIN_PLUGINS {
                                    let mut on = config.is_plugin_enabled(p.id);
                                    Frame::NONE
                                        .fill(theme.bg_secondary)
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::same(10))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_max_width(480.0);
                                                    ui.label(
                                                        RichText::new(format!("{}  [{}]", p.name, p.category))
                                                            .size(13.5)
                                                            .strong()
                                                            .color(theme.text_header),
                                                    );
                                                    ui.label(
                                                        RichText::new(p.description)
                                                            .size(12.0)
                                                            .color(theme.text_muted),
                                                    );
                                                });
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if discord_switch(ui, &mut on, theme).changed() {
                                                        config.plugins.insert(p.id.to_string(), on);
                                                        changed = true;
                                                    }
                                                });
                                            });
                                        });
                                    ui.add_space(6.0);
                                }
                                if changed {
                                    state.recompute_theme(config);
                                    actions.push(UiAction::SaveConfig);
                                }
                            }
                            SettingsTab::GameMode => {
                                let mut changed = false;
                                let gm = &mut config.game_mode;

                                changed |= settings_toggle_row(
                                    ui,
                                    "Auto-strip when switching to a game or another window",
                                    "Drops backbuffer & trims RAM to ~5-10 MB (0% CPU/GPU) while keeping the pure-Rust Gateway ping listener alive.",
                                    &mut gm.auto_hibernate,
                                    theme,
                                );
                                changed |= settings_toggle_row(
                                    ui,
                                    "Play default Discord ping sound on pings",
                                    "Plays Discord's ping sound natively via Win32 audio when pinged in Game Mode.",
                                    &mut gm.play_ping_sound,
                                    theme,
                                );
                                changed |= settings_toggle_row(
                                    ui,
                                    "Show Windows Toast notifications",
                                    "Displays native Windows 10/11 alerts for DMs, @mentions, and replies.",
                                    &mut gm.show_toast_notifications,
                                    theme,
                                );
                                changed |= settings_toggle_row(
                                    ui,
                                    "Alert on @everyone and @here",
                                    "Triggers Game Mode ping alerts for server-wide @everyone/@here mentions.",
                                    &mut gm.alert_on_everyone,
                                    theme,
                                );
                                changed |= settings_toggle_row(
                                    ui,
                                    "Flash taskbar on ping",
                                    "Highlights BuffCord on the Windows taskbar when a ping arrives.",
                                    &mut gm.flash_taskbar_on_ping,
                                    theme,
                                );
                                changed |= settings_toggle_row(
                                    ui,
                                    "Close button minimizes to system tray",
                                    "Keeps BuffCord listening for pings in the background when you click X.",
                                    &mut gm.close_to_tray,
                                    theme,
                                );

                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Test Ping Sound & Alert")
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(theme.accent),
                                        )
                                        .clicked()
                                    {
                                        actions.push(UiAction::TestPing);
                                    }
                                    if ui.button("Strip to Game Mode Now").clicked() {
                                        keep_open = false;
                                        actions.push(UiAction::StripNow);
                                    }
                                });

                                if changed {
                                    actions.push(UiAction::SaveConfig);
                                }
                            }
                            SettingsTab::Accounts => {
                                ui.label(
                                    RichText::new(
                                        "All saved Discord accounts are encrypted with Windows DPAPI. Switch accounts in under a second.",
                                    )
                                    .size(12.5)
                                    .color(theme.text_muted),
                                );
                                ui.add_space(10.0);
                                for acc in accounts.public_list() {
                                    Frame::NONE
                                        .fill(theme.bg_secondary)
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::same(10))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(&acc.display_name)
                                                            .size(14.0)
                                                            .strong()
                                                            .color(theme.text_header),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!("@{}", acc.username))
                                                            .size(12.0)
                                                            .color(theme.text_muted),
                                                    );
                                                });
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if ui.button("Remove").clicked() {
                                                        actions.push(UiAction::RemoveAccount(
                                                            acc.profile_id.clone(),
                                                        ));
                                                    }
                                                    if acc.is_active {
                                                        ui.label(
                                                            RichText::new("Active")
                                                                .strong()
                                                                .color(theme.green),
                                                        );
                                                    } else if ui.button("Switch").clicked() {
                                                        keep_open = false;
                                                        actions.push(UiAction::SwitchAccount(
                                                            acc.profile_id.clone(),
                                                        ));
                                                    }
                                                });
                                            });
                                        });
                                    ui.add_space(6.0);
                                }
                                ui.add_space(8.0);
                                let reset_armed = ui.input(|i| {
                                    i.modifiers.ctrl && i.modifiers.shift && i.modifiers.alt
                                }) || crate::memory::ctrl_shift_alt_held();
                                if reset_armed {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Factory Reset BuffCord")
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(theme.red),
                                        )
                                        .on_hover_text(
                                            "Ctrl+Shift+Alt held: click to completely factory reset BuffCord and wipe all local data.",
                                        )
                                        .clicked()
                                    {
                                        keep_open = false;
                                        actions.push(UiAction::FactoryReset);
                                    }
                                } else if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("+ Add Another Discord Account")
                                                .color(Color32::WHITE),
                                        )
                                        .fill(theme.accent),
                                    )
                                    .on_hover_text(
                                        "Add another Discord account (Hold Ctrl+Shift+Alt + click to factory reset BuffCord)",
                                    )
                                    .clicked()
                                {
                                    keep_open = false;
                                    actions.push(UiAction::StartAddAccount);
                                }
                            }
                            SettingsTab::QuickCss => {
                                ui.label(
                                    RichText::new(
                                        "Pure-Rust CSS Theme Engine: supports Discord :root variables (--background-primary, --background-secondary, --background-tertiary, --brand-experiment, --text-normal, --radius) and selectors (.chat, .sidebar, .guilds, .composer, .profile-card, .message:hover).",
                                    )
                                    .size(12.0)
                                    .color(theme.text_muted),
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Default Discord Dark").clicked() {
                                        state.quick_css_draft.clear();
                                        config.quick_css.clear();
                                        state.recompute_theme(config);
                                        actions.push(UiAction::SaveConfig);
                                    }
                                    if ui.button("Preset: Midnight Obsidian").clicked() {
                                        state.quick_css_draft = PRESET_MIDNIGHT_CSS.to_string();
                                        config.quick_css = state.quick_css_draft.clone();
                                        state.recompute_theme(config);
                                        actions.push(UiAction::SaveConfig);
                                    }
                                    if ui.button("Preset: Pure OLED Black").clicked() {
                                        state.quick_css_draft = PRESET_OLED_BLACK_CSS.to_string();
                                        config.quick_css = state.quick_css_draft.clone();
                                        state.recompute_theme(config);
                                        actions.push(UiAction::SaveConfig);
                                    }
                                });
                                ui.add_space(6.0);
                                let resp = ui.add_sized(
                                    vec2(560.0, 290.0),
                                    TextEdit::multiline(&mut state.quick_css_draft)
                                        .code_editor()
                                        .font(FontId::monospace(12.5)),
                                );
                                if resp.changed() {
                                    config.quick_css = state.quick_css_draft.clone();
                                    state.recompute_theme(config);
                                }
                                ui.add_space(8.0);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Apply & Save CSS").color(Color32::WHITE),
                                        )
                                        .fill(theme.accent),
                                    )
                                    .clicked()
                                {
                                    config.quick_css = state.quick_css_draft.clone();
                                    state.recompute_theme(config);
                                    actions.push(UiAction::SaveConfig);
                                    state.notify_banner("QuickCSS applied and saved.");
                                }
                            }
                            SettingsTab::EditProfile => {
                                ui.label(
                                    RichText::new("Update your Discord display name, pronouns, and About Me bio directly from BuffCord.")
                                        .size(12.5)
                                        .color(theme.text_muted),
                                );
                                ui.add_space(10.0);
                                ui.label("Display Name");
                                ui.add_sized(
                                    vec2(380.0, 28.0),
                                    TextEdit::singleline(&mut state.edit_display_name),
                                );
                                ui.add_space(6.0);
                                ui.label("Pronouns");
                                ui.add_sized(
                                    vec2(380.0, 28.0),
                                    TextEdit::singleline(&mut state.edit_pronouns),
                                );
                                ui.add_space(6.0);
                                ui.label("About Me / Bio");
                                ui.add_sized(
                                    vec2(480.0, 90.0),
                                    TextEdit::multiline(&mut state.edit_bio),
                                );
                                ui.add_space(10.0);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Save Profile Changes")
                                                .color(Color32::WHITE),
                                        )
                                        .fill(theme.accent),
                                    )
                                    .clicked()
                                {
                                    actions.push(UiAction::SaveOwnProfile {
                                        global_name: state.edit_display_name.clone(),
                                        bio: state.edit_bio.clone(),
                                        pronouns: state.edit_pronouns.clone(),
                                    });
                                }
                                if let Some(msg) = &state.edit_profile_status {
                                    ui.add_space(6.0);
                                    ui.label(RichText::new(msg).color(theme.green));
                                }
                            }
                            SettingsTab::About => {
                                ui.label(
                                    RichText::new(format!("BuffCord v{} by Buffer", state.version))
                                        .size(17.0)
                                        .strong()
                                        .color(theme.text_header),
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    "100% pure-Rust native Windows Discord client (zero Electron, zero always-on Chromium WebView2, zero GPU driver RAM bloat).",
                                );
                                ui.add_space(6.0);
                                ui.label(format!(
                                    "Live RAM footprint: {} MB total across {} process(es) (Rust core: {} MB).",
                                    state.ram.total_mb, state.ram.process_count, state.ram.host_mb
                                ));
                                ui.add_space(6.0);
                                ui.label("Inspired by Vencord (https://github.com/Vendicated/Vencord).");
                            }
                        }
                    });
                });
            });
        });

    if !keep_open {
        state.show_settings = false;
    }
}

fn settings_toggle_row(
    ui: &mut Ui,
    title: &str,
    sub: &str,
    value: &mut bool,
    theme: &BuffCordTheme,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width(480.0);
            ui.label(RichText::new(title).size(13.5).strong().color(theme.text_header));
            ui.label(RichText::new(sub).size(12.0).color(theme.text_muted));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if discord_switch(ui, value, theme).changed() {
                changed = true;
            }
        });
    });
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);
    changed
}

fn render_login_screen(
    ctx: &egui::Context,
    state: &mut BuffCordUiState,
    accounts: &AccountStore,
    actions: &mut Vec<UiAction>,
) {
    let theme = state.theme.clone();
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(theme.bg_tertiary))
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(36.0);
                Frame::NONE
                    .fill(theme.bg_primary)
                    .stroke(Stroke::new(1.0_f32, theme.border_subtle))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(26))
                    .show(ui, |ui| {
                        ui.set_width(520.0);

                        // Header
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                            ui.painter()
                                .rect_filled(r, CornerRadius::same(8), theme.accent);
                            paint_icon(ui.painter(), r.shrink(7.0), VectorIcon::Lightning, Color32::WHITE);
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("BuffCord")
                                        .size(20.0)
                                        .strong()
                                        .color(theme.text_header),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "Pure-Rust Discord Client v{} by Buffer  ({} MB RAM)",
                                        state.version, state.ram.total_mb
                                    ))
                                    .size(12.0)
                                    .color(theme.text_muted),
                                );
                            });

                            if !accounts.public_list().is_empty() && state.self_user.is_some() {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button("Back to Chat").clicked() {
                                        state.show_login = false;
                                    }
                                });
                            }
                        });

                        // Existing saved accounts (if any)
                        let saved = accounts.public_list();
                        if !saved.is_empty() {
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("SAVED ACCOUNTS")
                                    .size(11.0)
                                    .strong()
                                    .color(theme.text_muted),
                            );
                            ui.add_space(4.0);
                            for acc in saved {
                                Frame::NONE
                                    .fill(theme.bg_secondary)
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} (@{})",
                                                    acc.display_name, acc.username
                                                ))
                                                .size(13.5)
                                                .color(theme.text_header),
                                            );
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("Open").color(Color32::WHITE),
                                                        )
                                                        .fill(theme.accent),
                                                    )
                                                    .clicked()
                                                {
                                                    actions.push(UiAction::SwitchAccount(
                                                        acc.profile_id.clone(),
                                                    ));
                                                }
                                            });
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        }

                        ui.add_space(14.0);
                        ui.separator();
                        ui.add_space(10.0);

                        // Login method tabs
                        ui.horizontal(|ui| {
                            for (tab, label) in [
                                (LoginTab::QrCode, "QR Code (Instant)"),
                                (LoginTab::EmailPassword, "Email & Password"),
                                (LoginTab::Token, "Token"),
                            ] {
                                if ui
                                    .selectable_label(
                                        state.login_tab == tab,
                                        RichText::new(label).size(13.5),
                                    )
                                    .clicked()
                                {
                                    state.login_tab = tab;
                                    state.login_error = None;
                                    if tab == LoginTab::QrCode && state.qr_matrix.is_none() {
                                        actions.push(UiAction::RefreshQrLogin);
                                    }
                                }
                            }
                        });

                        ui.add_space(14.0);

                        match state.login_tab {
                            LoginTab::QrCode => {
                                ui.vertical_centered(|ui| {
                                    if let Some(qr) = &state.qr_matrix {
                                        let quiet = 2usize;
                                        let modules = qr.width + quiet * 2;
                                        let cell = (188.0 / modules as f32).floor().max(3.0);
                                        let side = cell * modules as f32;
                                        let (rect, _) =
                                            ui.allocate_exact_size(vec2(side, side), Sense::hover());
                                        ui.painter().rect_filled(
                                            rect,
                                            CornerRadius::same(8),
                                            Color32::WHITE,
                                        );
                                        for y in 0..qr.width {
                                            for x in 0..qr.width {
                                                if qr.dark_modules[y * qr.width + x] {
                                                    let cell_rect = egui::Rect::from_min_size(
                                                        pos2(
                                                            rect.min.x + (x + quiet) as f32 * cell,
                                                            rect.min.y + (y + quiet) as f32 * cell,
                                                        ),
                                                        vec2(cell, cell),
                                                    );
                                                    ui.painter().rect_filled(
                                                        cell_rect,
                                                        CornerRadius::ZERO,
                                                        Color32::BLACK,
                                                    );
                                                }
                                            }
                                        }
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new(
                                                "Scan with the Discord mobile app to log in instantly (zero browser, zero captcha).",
                                            )
                                            .size(12.5)
                                            .color(theme.text_muted),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new(&state.qr_status)
                                                .size(13.0)
                                                .color(theme.text_muted),
                                        );
                                    }
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        if ui.button("Refresh QR Code").clicked() {
                                            actions.push(UiAction::RefreshQrLogin);
                                        }
                                        if ui.button("Use Browser Login Popup").clicked() {
                                            actions.push(UiAction::OpenCaptchaLoginWindow);
                                        }
                                    });
                                });
                            }
                            LoginTab::EmailPassword => {
                                if let Some(ticket) = state.login_mfa_ticket.clone() {
                                    ui.label(
                                        RichText::new("Two-Factor Authentication Code")
                                            .size(13.5)
                                            .strong()
                                            .color(theme.text_header),
                                    );
                                    ui.add_sized(
                                        vec2(320.0, 30.0),
                                        TextEdit::singleline(&mut state.login_mfa_code)
                                            .hint_text("6-digit authenticator code"),
                                    );
                                    ui.add_space(8.0);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Verify 2FA").color(Color32::WHITE),
                                            )
                                            .fill(theme.accent),
                                        )
                                        .clicked()
                                    {
                                        state.login_busy = true;
                                        actions.push(UiAction::SubmitMfaCode {
                                            ticket,
                                            code: state.login_mfa_code.clone(),
                                        });
                                    }
                                } else {
                                    ui.label("Email or Phone Number");
                                    ui.add_sized(
                                        vec2(460.0, 30.0),
                                        TextEdit::singleline(&mut state.login_email),
                                    );
                                    ui.add_space(8.0);
                                    ui.label("Password");
                                    let pw_resp = ui.add_sized(
                                        vec2(460.0, 30.0),
                                        TextEdit::singleline(&mut state.login_password)
                                            .password(true),
                                    );
                                    ui.add_space(10.0);
                                    let enter = pw_resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(Key::Enter));
                                    ui.horizontal(|ui| {
                                        if (ui
                                            .add_enabled(
                                                !state.login_busy,
                                                egui::Button::new(
                                                    RichText::new("Log In").color(Color32::WHITE),
                                                )
                                                .fill(theme.accent),
                                            )
                                            .clicked()
                                            || enter)
                                            && !state.login_email.trim().is_empty()
                                        {
                                            state.login_busy = true;
                                            state.login_error = None;
                                            actions.push(UiAction::SubmitEmailLogin {
                                                email: state.login_email.trim().to_string(),
                                                password: state.login_password.clone(),
                                            });
                                        }
                                        if state.login_needs_captcha {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(
                                                            "Complete Captcha in Popup",
                                                        )
                                                        .color(Color32::WHITE),
                                                    )
                                                    .fill(theme.green),
                                                )
                                                .clicked()
                                            {
                                                actions.push(UiAction::OpenCaptchaLoginWindow);
                                            }
                                        } else if ui.button("Browser Captcha Login").clicked() {
                                            actions.push(UiAction::OpenCaptchaLoginWindow);
                                        }
                                    });
                                }
                            }
                            LoginTab::Token => {
                                ui.label("Discord Session Token (encrypted locally via Windows DPAPI)");
                                ui.add_sized(
                                    vec2(460.0, 30.0),
                                    TextEdit::singleline(&mut state.login_token_input)
                                        .password(true)
                                        .hint_text("Paste token here"),
                                );
                                ui.add_space(10.0);
                                if ui
                                    .add_enabled(
                                        !state.login_busy,
                                        egui::Button::new(
                                            RichText::new("Log In with Token")
                                                .color(Color32::WHITE),
                                        )
                                        .fill(theme.accent),
                                    )
                                    .clicked()
                                    && !state.login_token_input.trim().is_empty()
                                {
                                    state.login_busy = true;
                                    state.login_error = None;
                                    actions.push(UiAction::SubmitTokenLogin(
                                        state.login_token_input.trim().trim_matches('"').to_string(),
                                    ));
                                }
                            }
                        }

                        if let Some(st) = &state.login_status {
                            ui.add_space(8.0);
                            ui.label(RichText::new(st).size(12.5).color(theme.green));
                        }
                        if let Some(err) = &state.login_error {
                            ui.add_space(8.0);
                            ui.label(RichText::new(err).size(12.5).color(theme.red));
                        }
                    });
            });
        });
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        format!("{}...", s.chars().take(max_chars.saturating_sub(3)).collect::<String>())
    }
}
