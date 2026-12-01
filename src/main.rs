#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! **BuffCord (`BC.exe`) v3.3.1 — Pure-Rust Native Windows Discord Client by Buffer.**
//!
//! Architecture:
//! - 100% native Rust UI (`tao` + `egui` + Win32 GDI `DIBSection` software rasterizer)
//!   -> Zero Electron, zero always-on Chromium WebView2, zero GPU driver DLL RAM bloat!
//!   -> ~20-38 MB active RAM, ~5-10 MB Game Mode RAM, <50 ms cold startup!
//! - Single native Rust Discord Gateway v10 (`zlib-stream`) + REST v9 client over `rustls`.
//! - Live QuickCSS theme engine (`:root` variables + selectors), native non-blank Profile Cards,
//!   official Discord QR Code Remote Auth v2, multi-account DPAPI vault, Quests, Friends, Search,
//!   Pins, Vencord-inspired plugins, and authentic Discord ping sound / Windows Toast alerts.
//! - On-demand zero-idle WebView2 popup spawned ONLY when joining Voice/Video/ScreenShare
//!   (with `WebScreenShareFixes`) or solving a Captcha login, then completely destroyed when closed.

mod accounts;
mod config;
mod crypto;
mod css;
mod discord;
mod icon;
mod memory;
mod notify;
mod plugins;
mod renderer;
mod ui;

use accounts::{AccountStore, AuthenticatedAccount};
use config::{data_dir, factory_reset_data_dir, BuffCordConfig};
use discord::api::{self, LoginOutcome};
use discord::gateway::{spawn_gateway, GatewayEvent, GatewayHandle, PingNotification};
use discord::images::{DecodedImage, ImageCache};
use discord::remote_auth::{spawn_qr_login, RemoteAuthEvent, RemoteAuthHandle};
use discord::{
    safe_prefix, DiscordChannel, DiscordGuild, DiscordMessage, DiscordProfile, DiscordQuest,
    DiscordUser, DiskStateCache, GuildFolder, ReadStateTracker, Relationship,
};
use egui::{
    pos2, vec2, Event as EguiEvent, FontData, FontDefinitions, FontFamily, Key as EguiKey,
    Modifiers, MouseWheelUnit, OutputCommand, PointerButton, Pos2, RawInput, Rect, ViewportId,
    ViewportInfo,
};
use memory::{
    acquire_single_instance, bring_hwnd_to_front, flash_taskbar_window, is_window_minimized,
    measure_process_tree_memory, open_external_url, pick_open_file, read_clipboard_text,
    trim_process_tree_memory, write_clipboard_text, MemoryStats,
};
use notify::{
    init_cached_ping_sound, play_ping_sound, register_windows_toast_aumid,
    remove_windows_toast_aumid, show_ping_toast,
};
use renderer::GdiEguiRenderer;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{ElementState, Event, MouseButton, MouseScrollDelta, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::keyboard::{KeyCode, ModifiersState};
use tao::window::{Window, WindowBuilder, WindowId};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton as TrayMouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use ui::{render_app, BuffCordUiState, LoginTab, MainView, UiAction, CALL_INJECT_JS};
use wry::{WebContext, WebView, WebViewBuilder};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// All async background events delivered directly to the main `tao` event loop.
enum AppEvent {
    Gateway(GatewayEvent),
    RestHydrated {
        self_user: Option<DiscordUser>,
        guilds: Option<Vec<DiscordGuild>>,
        guild_folders: Option<Vec<GuildFolder>>,
        dm_channels: Option<Vec<DiscordChannel>>,
        relationships: Option<Vec<Relationship>>,
    },
    GuildChannelsLoaded {
        guild_id: String,
        channels: Vec<DiscordChannel>,
    },
    RemoteAuth(RemoteAuthEvent),
    ImageReady(DecodedImage),
    MessagesLoaded {
        channel_id: String,
        result: Result<Vec<DiscordMessage>, String>,
        prepend: bool,
    },
    MessageSent {
        channel_id: String,
        message: DiscordMessage,
    },
    AttachmentPicked(Option<std::path::PathBuf>),
    ProfileLoaded {
        user_id: String,
        result: Result<DiscordProfile, String>,
    },
    DmOpened(Result<DiscordChannel, String>),
    PinsLoaded {
        result: Result<Vec<DiscordMessage>, String>,
    },
    SearchLoaded(Result<Vec<DiscordMessage>, String>),
    QuestsLoaded(Result<Vec<DiscordQuest>, String>),
    OwnProfileSaved(Result<(), String>),
    LoginOutcome(LoginOutcome),
    MfaResult(Result<String, String>),
    TokenVerified {
        token: String,
        result: Result<DiscordUser, String>,
    },
    CaptchaTokenCaptured(String),
    OpenCaptchaPopup,
    RamUpdated(MemoryStats),
    TrayMenu(String),
    TrayRestore,
    BannerNotice(String),
}

/// Optional on-demand WebView2 window (only alive during a Voice/Video/ScreenShare call or Captcha login).
struct PopupWebView {
    window: Window,
    _webview: WebView,
    _web_context: WebContext,
    kind: PopupKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopupKind {
    Call,
    CaptchaLogin,
}

#[cfg(target_os = "windows")]
fn raw_hwnd(window: &Window) -> isize {
    use tao::platform::windows::WindowExtWindows;
    window.hwnd()
}

#[cfg(not(target_os = "windows"))]
fn raw_hwnd(_window: &Window) -> isize {
    0
}

#[cfg(target_os = "windows")]
fn apply_windows_dark_titlebar(hwnd_raw: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_windows_dark_titlebar(_hwnd_raw: isize) {}

fn setup_native_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("segoe_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
            break;
        }
    }

    // Windows stores emoji and many Discord-style channel symbols in a separate font.
    // Add it as a true glyph fallback for both normal text and monospace/code text so
    // channel names, messages, reactions, and emoji-picker entries don't become tofu boxes.
    for (name, path) in [
        ("segoe_emoji", r"C:\Windows\Fonts\seguiemj.ttf"),
        ("segoe_symbol", r"C:\Windows\Fonts\seguisym.ttf"),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                let fallbacks = fonts.families.entry(family).or_default();
                if !fallbacks.iter().any(|font| font == name) {
                    fallbacks.push(name.to_owned());
                }
            }
        }
    }
    ctx.set_fonts(fonts);
}

#[allow(clippy::too_many_arguments)]
fn spawn_popup_webview(
    target: &EventLoopWindowTarget<AppEvent>,
    proxy: EventLoopProxy<AppEvent>,
    base_dir: &std::path::Path,
    profile_id: &str,
    url: &str,
    title: &str,
    token: Option<&str>,
    kind: PopupKind,
) -> Option<PopupWebView> {
    let win_icon = icon::window_icon();
    let window = WindowBuilder::new()
        .with_title(title)
        .with_inner_size(LogicalSize::new(980.0, 680.0))
        .with_window_icon(win_icon)
        .build(target)
        .ok()?;
    apply_windows_dark_titlebar(raw_hwnd(&window));

    let profile_dir = accounts::profile_webview_dir(base_dir, profile_id);
    let _ = std::fs::create_dir_all(&profile_dir);
    let mut web_context = WebContext::new(Some(profile_dir));

    let mut init_script = CALL_INJECT_JS.to_string();
    if let Some(tok) = token {
        let escaped = serde_json::to_string(tok).unwrap_or_else(|_| "\"\"".to_string());
        init_script = format!(
            "try {{ if (location.hostname.endsWith('discord.com') && !localStorage.getItem('token')) {{ localStorage.setItem('token', JSON.stringify({escaped})); }} }} catch(_) {{}}\n{init_script}"
        );
    }

    let ipc_proxy = proxy.clone();
    let builder = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(url)
        .with_initialization_script(&init_script)
        .with_ipc_handler(move |req| {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(req.body()) {
                if v.get("type").and_then(|x| x.as_str()) == Some("token_captured") {
                    if let Some(t) = v.get("token").and_then(|x| x.as_str()) {
                        let _ = ipc_proxy.send_event(AppEvent::CaptchaTokenCaptured(t.to_string()));
                    }
                }
            }
        });

    let webview = builder.build(&window).ok()?;
    Some(PopupWebView {
        window,
        _webview: webview,
        _web_context: web_context,
        kind,
    })
}

fn translate_keycode(code: KeyCode) -> Option<EguiKey> {
    Some(match code {
        KeyCode::ArrowDown => EguiKey::ArrowDown,
        KeyCode::ArrowLeft => EguiKey::ArrowLeft,
        KeyCode::ArrowRight => EguiKey::ArrowRight,
        KeyCode::ArrowUp => EguiKey::ArrowUp,
        KeyCode::Escape => EguiKey::Escape,
        KeyCode::Tab => EguiKey::Tab,
        KeyCode::Backspace | KeyCode::NumpadBackspace => EguiKey::Backspace,
        KeyCode::Enter | KeyCode::NumpadEnter => EguiKey::Enter,
        KeyCode::Space => EguiKey::Space,
        KeyCode::Delete => EguiKey::Delete,
        KeyCode::Home => EguiKey::Home,
        KeyCode::End => EguiKey::End,
        KeyCode::PageUp => EguiKey::PageUp,
        KeyCode::PageDown => EguiKey::PageDown,
        KeyCode::Digit0 => EguiKey::Num0,
        KeyCode::Digit1 => EguiKey::Num1,
        KeyCode::Digit2 => EguiKey::Num2,
        KeyCode::Digit3 => EguiKey::Num3,
        KeyCode::Digit4 => EguiKey::Num4,
        KeyCode::Digit5 => EguiKey::Num5,
        KeyCode::Digit6 => EguiKey::Num6,
        KeyCode::Digit7 => EguiKey::Num7,
        KeyCode::Digit8 => EguiKey::Num8,
        KeyCode::Digit9 => EguiKey::Num9,
        KeyCode::KeyA => EguiKey::A,
        KeyCode::KeyB => EguiKey::B,
        KeyCode::KeyC => EguiKey::C,
        KeyCode::KeyD => EguiKey::D,
        KeyCode::KeyE => EguiKey::E,
        KeyCode::KeyF => EguiKey::F,
        KeyCode::KeyG => EguiKey::G,
        KeyCode::KeyH => EguiKey::H,
        KeyCode::KeyI => EguiKey::I,
        KeyCode::KeyJ => EguiKey::J,
        KeyCode::KeyK => EguiKey::K,
        KeyCode::KeyL => EguiKey::L,
        KeyCode::KeyM => EguiKey::M,
        KeyCode::KeyN => EguiKey::N,
        KeyCode::KeyO => EguiKey::O,
        KeyCode::KeyP => EguiKey::P,
        KeyCode::KeyQ => EguiKey::Q,
        KeyCode::KeyR => EguiKey::R,
        KeyCode::KeyS => EguiKey::S,
        KeyCode::KeyT => EguiKey::T,
        KeyCode::KeyU => EguiKey::U,
        KeyCode::KeyV => EguiKey::V,
        KeyCode::KeyW => EguiKey::W,
        KeyCode::KeyX => EguiKey::X,
        KeyCode::KeyY => EguiKey::Y,
        KeyCode::KeyZ => EguiKey::Z,
        _ => return None,
    })
}

fn modifiers_from_tao(m: ModifiersState) -> Modifiers {
    let ctrl = m.control_key();
    Modifiers {
        alt: m.alt_key(),
        ctrl,
        shift: m.shift_key(),
        mac_cmd: false,
        command: ctrl,
    }
}

fn main() {
    let Some(_single_instance) = acquire_single_instance() else {
        return;
    };

    // Install ring crypto provider for rustls 0.23 (shared by reqwest & tokio-tungstenite)
    let _ = rustls::crypto::ring::default_provider().install_default();

    let base_dir: PathBuf = data_dir();
    let _ = std::fs::create_dir_all(&base_dir);
    let crash_log_dir = base_dir.clone();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic".to_string()
        };
        let entry = format!("[BuffCord v{APP_VERSION}] PANIC at {loc}: {msg}\n");
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(crash_log_dir.join("crash.log"))
            .and_then(|mut f| std::io::Write::write_all(&mut f, entry.as_bytes()));
    }));
    register_windows_toast_aumid(&base_dir);
    init_cached_ping_sound(&base_dir);

    let mut config = BuffCordConfig::load_from(&base_dir);
    let mut accounts = AccountStore::load_from(&base_dir);
    accounts.prune_unauthenticated(&base_dir, None);

    // Lightweight 2-thread Tokio runtime keeps stack memory tiny (<2 MB)
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("Failed to start BuffCord async runtime");
    let rt_handle = rt.handle().clone();
    notify::spawn_fetch_official_discord_ping(&rt_handle, base_dir.clone());

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let win_icon = icon::window_icon();
    let main_window = WindowBuilder::new()
        .with_title("BuffCord")
        .with_inner_size(LogicalSize::new(
            config.window_width.max(920) as f64,
            config.window_height.max(620) as f64,
        ))
        .with_min_inner_size(LogicalSize::new(760.0, 500.0))
        .with_window_icon(win_icon)
        .build(&event_loop)
        .expect("Failed to create BuffCord window");
    let main_window_id: WindowId = main_window.id();
    let main_hwnd = raw_hwnd(&main_window);
    apply_windows_dark_titlebar(main_hwnd);

    // Windows System Tray icon + menu
    let tray_menu = Menu::new();
    let mi_open = MenuItem::new("Open BuffCord", true, None);
    let mi_strip = MenuItem::new("Strip to Game Mode", true, None);
    let mi_settings = MenuItem::new("BuffCord Settings", true, None);
    let mi_test_ping = MenuItem::new("Test Ping Sound", true, None);
    let mi_quit = MenuItem::new("Quit BuffCord", true, None);
    let _ = tray_menu.append_items(&[
        &mi_open,
        &mi_strip,
        &mi_settings,
        &mi_test_ping,
        &PredefinedMenuItem::separator(),
        &mi_quit,
    ]);

    let tray_icon = icon::tray_icon(false).and_then(|ico| {
        TrayIconBuilder::new()
            .with_menu(Box::new(tray_menu))
            .with_tooltip("BuffCord - Pure-Rust Discord Client")
            .with_icon(ico)
            .build()
            .ok()
    });

    let id_open = mi_open.id().0.clone();
    let id_strip = mi_strip.id().0.clone();
    let id_settings = mi_settings.id().0.clone();
    let id_test_ping = mi_test_ping.id().0.clone();
    let id_quit = mi_quit.id().0.clone();

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
        let _ = menu_proxy.send_event(AppEvent::TrayMenu(ev.id.0));
    })));
    let tray_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: TrayMouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = ev
        {
            let _ = tray_proxy.send_event(AppEvent::TrayRestore);
        }
    }));

    // Pure-Rust `egui` + zero-GPU GDI renderer
    let egui_ctx = egui::Context::default();
    setup_native_fonts(&egui_ctx);
    let mut renderer = GdiEguiRenderer::new();
    let mut images = ImageCache::new();

    // Active account & instant disk cache hydration (<5 ms cold start!)
    let active_token: Option<String> = accounts
        .active_account()
        .and_then(|a| a.decrypt_token());
    let has_account = active_token.is_some();

    let mut ui_state = BuffCordUiState::new(APP_VERSION, &config, has_account);
    ui_state.ram = measure_process_tree_memory();

    let mut current_token = active_token;
    let mut current_profile_id = accounts.active_profile_id.clone();

    if let Some(pid) = current_profile_id.as_deref() {
        if config.is_plugin_enabled("turbo_cache") {
            if let Some(cached) = DiskStateCache::load(&base_dir, pid) {
                ui_state.self_user = cached.self_user.clone();
                if let Some(u) = &cached.self_user {
                    ui_state.edit_display_name = u.display_name().to_string();
                }
                ui_state.guilds = cached.guilds;
                ui_state.guild_folders = cached.guild_folders;
                ui_state.dm_channels = cached.dm_channels;
                ui_state.messages = cached.recent_messages;
                ui_state.selected_guild_id = cached.last_guild_id;
                ui_state.selected_channel_id = cached.last_channel_id;
            }
        }
    }

    let mut gateway: Option<GatewayHandle> = None;
    let mut remote_auth: Option<RemoteAuthHandle> = None;
    let mut popup_webview: Option<PopupWebView> = None;

    let start_gateway = |tok: &str,
                         gw_slot: &mut Option<GatewayHandle>,
                         ui_st: &mut BuffCordUiState,
                         rt_h: &tokio::runtime::Handle,
                         px: &EventLoopProxy<AppEvent>,
                         aoe: bool| {
        if let Some(old) = gw_slot.take() {
            old.stop();
        }
        ui_st.gateway_status = "Connecting...".to_string();
        spawn_rest_hydration(rt_h, px, tok.to_string());
        let ev_px = px.clone();
        *gw_slot = Some(spawn_gateway(rt_h, tok.to_string(), aoe, move |ev| {
            let _ = ev_px.send_event(AppEvent::Gateway(ev));
        }));
    };

    let start_qr = |qr_slot: &mut Option<RemoteAuthHandle>,
                    ui_st: &mut BuffCordUiState,
                    rt_h: &tokio::runtime::Handle,
                    px: &EventLoopProxy<AppEvent>| {
        if let Some(old) = qr_slot.take() {
            old.stop();
        }
        ui_st.qr_matrix = None;
        ui_st.qr_status = "Generating Discord QR code...".to_string();
        let ev_px = px.clone();
        *qr_slot = Some(spawn_qr_login(rt_h, move |ev| {
            let _ = ev_px.send_event(AppEvent::RemoteAuth(ev));
        }));
    };

    if let Some(tok) = current_token.as_deref() {
        start_gateway(
            tok,
            &mut gateway,
            &mut ui_state,
            &rt_handle,
            &proxy,
            config.game_mode.alert_on_everyone,
        );
    } else {
        start_qr(&mut remote_auth, &mut ui_state, &rt_handle, &proxy);
    }

    // Background RAM meter (polls every 3s)
    {
        let ram_px = proxy.clone();
        rt_handle.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let stats = measure_process_tree_memory();
                if ram_px.send_event(AppEvent::RamUpdated(stats)).is_err() {
                    break;
                }
            }
        });
    }

    let start_instant = Instant::now();
    let mut pending_events: Vec<EguiEvent> = Vec::new();
    let mut current_modifiers = ModifiersState::empty();
    let mut pointer_pos = Pos2::ZERO;
    let mut window_focused = true;
    let mut stripped_game_mode = false;
    let mut focus_lost_at: Option<Instant> = None;
    let mut needs_redraw = true;
    let mut next_repaint_at = Instant::now();
    let mut prefetched_channels: HashSet<String> = HashSet::new();
    let mut last_cache_save = Instant::now();

    let _keep_tray_alive = tray_icon;

    event_loop.run(move |event, target, control_flow| {
        let now = Instant::now();

        // Delayed Game Mode auto-strip when tabbed out
        if let Some(lost_at) = focus_lost_at {
            if !window_focused
                && !stripped_game_mode
                && popup_webview.is_none()
                && config.should_auto_hibernate()
                && now.duration_since(lost_at)
                    >= Duration::from_millis(config.game_mode.hibernate_delay_ms)
            {
                stripped_game_mode = true;
                focus_lost_at = None;
                renderer.release_surface();
                images.trim_for_game_mode();
                trim_process_tree_memory();
                ui_state.ram = measure_process_tree_memory();
            }
        }

        // Periodic lightweight disk cache snapshot (every 45s)
        if !stripped_game_mode
            && !ui_state.show_login
            && config.is_plugin_enabled("turbo_cache")
            && now.duration_since(last_cache_save) > Duration::from_secs(45)
        {
            last_cache_save = now;
            if let Some(pid) = current_profile_id.as_deref() {
                let mut recent_messages = HashMap::new();
                if let Some(cid) = &ui_state.selected_channel_id {
                    if let Some(ms) = ui_state.messages.get(cid) {
                        let start = ms.len().saturating_sub(35);
                        recent_messages.insert(cid.clone(), ms[start..].to_vec());
                    }
                }
                let snap = DiskStateCache {
                    self_user: ui_state.self_user.clone(),
                    guilds: ui_state.guilds.clone(),
                    guild_folders: ui_state.guild_folders.clone(),
                    dm_channels: ui_state.dm_channels.clone(),
                    last_guild_id: ui_state.selected_guild_id.clone(),
                    last_channel_id: ui_state.selected_channel_id.clone(),
                    recent_messages,
                };
                snap.save(&base_dir, pid);
            }
        }

        match event {
            Event::WindowEvent {
                window_id, event, ..
            } => {
                if let Some(ref pop) = popup_webview {
                    if window_id == pop.window.id() {
                        if matches!(event, WindowEvent::CloseRequested | WindowEvent::Destroyed) {
                            let was_call = pop.kind == PopupKind::Call;
                            popup_webview = None;
                            if was_call {
                                ui_state.call_window_open = false;
                                ui_state.call_started_at = None;
                                ui_state.call_label.clear();
                                ui_state.notify_banner("Call window closed. WebView2 RAM freed.");
                            }
                            trim_process_tree_memory();
                            ui_state.ram = measure_process_tree_memory();
                            needs_redraw = true;
                        }
                        return;
                    }
                }

                if window_id != main_window_id {
                    return;
                }

                match event {
                    WindowEvent::CloseRequested => {
                        if config.game_mode.close_to_tray {
                            main_window.set_visible(false);
                            if popup_webview.is_none() {
                                stripped_game_mode = true;
                                renderer.release_surface();
                                images.trim_for_game_mode();
                                trim_process_tree_memory();
                            }
                        } else {
                            if let Some(gw) = gateway.take() {
                                gw.stop();
                            }
                            if let Some(qr) = remote_auth.take() {
                                qr.stop();
                            }
                            popup_webview = None;
                            let _ = config.save_to(&base_dir);
                            let _ = accounts.save_to(&base_dir);
                            *control_flow = ControlFlow::Exit;
                        }
                    }
                    WindowEvent::Focused(focused) => {
                        window_focused = focused;
                        if focused {
                            focus_lost_at = None;
                            stripped_game_mode = false;
                            needs_redraw = true;
                        } else if config.should_auto_hibernate() && popup_webview.is_none() {
                            focus_lost_at = Some(Instant::now());
                        }
                    }
                    WindowEvent::Resized(size) => {
                        if size.width > 0 && size.height > 0 {
                            let scale = main_window.scale_factor();
                            config.window_width = (size.width as f64 / scale) as u32;
                            config.window_height = (size.height as f64 / scale) as u32;
                            if is_window_minimized(main_hwnd)
                                && config.should_auto_hibernate()
                                && popup_webview.is_none()
                            {
                                stripped_game_mode = true;
                                renderer.release_surface();
                                images.trim_for_game_mode();
                                trim_process_tree_memory();
                            } else {
                                stripped_game_mode = false;
                                needs_redraw = true;
                            }
                        }
                    }
                    WindowEvent::ModifiersChanged(mods) => {
                        current_modifiers = mods;
                        needs_redraw = true;
                    }
                    WindowEvent::CursorMoved { position, .. } => {
                        let scale = main_window.scale_factor() as f32;
                        pointer_pos = pos2(position.x as f32 / scale, position.y as f32 / scale);
                        pending_events.push(EguiEvent::PointerMoved(pointer_pos));
                        needs_redraw = true;
                    }
                    WindowEvent::CursorLeft { .. } => {
                        pending_events.push(EguiEvent::PointerGone);
                        needs_redraw = true;
                    }
                    WindowEvent::MouseInput { state, button, .. } => {
                        let btn = match button {
                            MouseButton::Left => Some(PointerButton::Primary),
                            MouseButton::Right => Some(PointerButton::Secondary),
                            MouseButton::Middle => Some(PointerButton::Middle),
                            _ => None,
                        };
                        if let Some(b) = btn {
                            pending_events.push(EguiEvent::PointerButton {
                                pos: pointer_pos,
                                button: b,
                                pressed: state == ElementState::Pressed,
                                modifiers: modifiers_from_tao(current_modifiers),
                            });
                            needs_redraw = true;
                        }
                    }
                    WindowEvent::MouseWheel { delta, .. } => {
                        let scale = main_window.scale_factor() as f32;
                        let (unit, d) = match delta {
                            MouseScrollDelta::LineDelta(x, y) => {
                                (MouseWheelUnit::Line, vec2(x, y))
                            }
                            MouseScrollDelta::PixelDelta(PhysicalPosition { x, y }) => {
                                (MouseWheelUnit::Point, vec2(x as f32 / scale, y as f32 / scale))
                            }
                            _ => (MouseWheelUnit::Line, vec2(0.0, 0.0)),
                        };
                        pending_events.push(EguiEvent::MouseWheel {
                            unit,
                            delta: d,
                            modifiers: modifiers_from_tao(current_modifiers),
                        });
                        needs_redraw = true;
                    }
                    WindowEvent::KeyboardInput { event: key_ev, .. } => {
                        let pressed = key_ev.state == ElementState::Pressed;
                        let mods = modifiers_from_tao(current_modifiers);

                        // Global Ctrl + Alt + Shift + F Factory Reset hotkey (works anywhere!)
                        if pressed
                            && !key_ev.repeat
                            && key_ev.physical_key == KeyCode::KeyF
                            && ((mods.ctrl && mods.alt && mods.shift)
                                || memory::ctrl_shift_alt_held())
                        {
                            execute_ui_action(
                                UiAction::FactoryReset,
                                target,
                                &mut ui_state,
                                &mut config,
                                &mut accounts,
                                &mut current_token,
                                &mut current_profile_id,
                                &mut gateway,
                                &mut remote_auth,
                                &mut popup_webview,
                                &mut renderer,
                                &mut images,
                                &mut stripped_game_mode,
                                &mut prefetched_channels,
                                &rt_handle,
                                &proxy,
                                &base_dir,
                                &main_window,
                                main_hwnd,
                            );
                            needs_redraw = true;
                            return;
                        }

                        if pressed && mods.ctrl {
                            match key_ev.physical_key {
                                KeyCode::KeyC => {
                                    pending_events.push(EguiEvent::Copy);
                                    needs_redraw = true;
                                    return;
                                }
                                KeyCode::KeyX => {
                                    pending_events.push(EguiEvent::Cut);
                                    needs_redraw = true;
                                    return;
                                }
                                KeyCode::KeyV => {
                                    if let Some(clip) = read_clipboard_text() {
                                        pending_events.push(EguiEvent::Paste(clip));
                                        needs_redraw = true;
                                    }
                                    return;
                                }
                                _ => {}
                            }
                        }

                        if let Some(ekey) = translate_keycode(key_ev.physical_key) {
                            pending_events.push(EguiEvent::Key {
                                key: ekey,
                                physical_key: Some(ekey),
                                pressed,
                                repeat: key_ev.repeat,
                                modifiers: mods,
                            });
                        }
                        if pressed && !mods.ctrl && !mods.alt {
                            if let Some(txt) = key_ev.text {
                                let clean: String = txt.chars().filter(|c| !c.is_control()).collect();
                                if !clean.is_empty() {
                                    pending_events.push(EguiEvent::Text(clean));
                                }
                            }
                        }
                        needs_redraw = true;
                    }
                    WindowEvent::DroppedFile(path)
                        if !ui_state.show_login && ui_state.selected_channel_id.is_some() =>
                    {
                        ui_state.pending_attachment = Some(path);
                        needs_redraw = true;
                    }
                    _ => {}
                }
            }

            Event::UserEvent(app_ev) => match app_ev {
                AppEvent::ImageReady(decoded) => {
                    images.insert_decoded(&egui_ctx, decoded);
                    needs_redraw = true;
                }
                AppEvent::RamUpdated(stats) => {
                    ui_state.ram = stats;
                    if !stripped_game_mode {
                        needs_redraw = true;
                    }
                }
                AppEvent::BannerNotice(msg) => {
                    ui_state.notify_banner(msg);
                    needs_redraw = true;
                }
                AppEvent::OpenCaptchaPopup => {
                    if popup_webview.is_some() {
                        ui_state.login_error = Some("A BuffCord popup window is already open.".to_string());
                    } else {
                        let profile_id = current_profile_id
                            .clone()
                            .unwrap_or_else(|| "captcha_login".to_string());
                        popup_webview = spawn_popup_webview(
                            target,
                            proxy.clone(),
                            &base_dir,
                            &profile_id,
                            "https://discord.com/login",
                            "BuffCord - Discord Login",
                            None,
                            PopupKind::CaptchaLogin,
                        );
                        if popup_webview.is_none() {
                            ui_state.login_error = Some(
                                "Could not create the Discord login window. Use the QR code login instead.".to_string(),
                            );
                        }
                    }
                    needs_redraw = true;
                }
                AppEvent::TrayRestore => {
                    main_window.set_visible(true);
                    bring_hwnd_to_front(main_hwnd);
                    stripped_game_mode = false;
                    focus_lost_at = None;
                    needs_redraw = true;
                }
                AppEvent::TrayMenu(id) => {
                    if id == id_open {
                        main_window.set_visible(true);
                        bring_hwnd_to_front(main_hwnd);
                        stripped_game_mode = false;
                        needs_redraw = true;
                    } else if id == id_strip {
                        main_window.set_visible(false);
                        if popup_webview.is_none() {
                            stripped_game_mode = true;
                            renderer.release_surface();
                            images.trim_for_game_mode();
                            trim_process_tree_memory();
                        }
                    } else if id == id_settings {
                        main_window.set_visible(true);
                        bring_hwnd_to_front(main_hwnd);
                        stripped_game_mode = false;
                        ui_state.show_settings = true;
                        needs_redraw = true;
                    } else if id == id_test_ping {
                        play_ping_sound();
                        show_ping_toast(
                            "BuffCord Test Ping",
                            "Default Discord ping sound + Windows Toast are active!",
                            &base_dir,
                        );
                    } else if id == id_quit {
                        if let Some(gw) = gateway.take() {
                            gw.stop();
                        }
                        if let Some(qr) = remote_auth.take() {
                            qr.stop();
                        }
                        popup_webview = None;
                        let _ = config.save_to(&base_dir);
                        let _ = accounts.save_to(&base_dir);
                        *control_flow = ControlFlow::Exit;
                    }
                }
                AppEvent::Gateway(gw_ev) => {
                    handle_gateway_event(
                        gw_ev,
                        &mut ui_state,
                        &config,
                        &mut accounts,
                        current_profile_id.as_deref(),
                        current_token.as_deref(),
                        &base_dir,
                        main_hwnd,
                        window_focused,
                        stripped_game_mode,
                        &rt_handle,
                        &proxy,
                    );
                    if !stripped_game_mode {
                        needs_redraw = true;
                    }
                }
                AppEvent::RestHydrated {
                    self_user,
                    guilds,
                    guild_folders,
                    dm_channels,
                    relationships,
                } => {
                    if let Some(u) = self_user {
                        ui_state.users.insert(u.id.clone(), u.clone());
                        if ui_state.self_user.is_none() {
                            ui_state.edit_display_name = u.display_name().to_string();
                        }
                        ui_state.self_user = Some(u);
                    }
                    if let Some(gs) = guilds.filter(|g| !g.is_empty()) {
                        if ui_state.guilds.is_empty() {
                            ui_state.guilds = gs;
                        }
                    }
                    if let Some(folders) = guild_folders.filter(|f| !f.is_empty()) {
                        if ui_state.guild_folders.is_empty() {
                            ui_state.guild_folders = folders;
                        }
                    }
                    if let Some(dms) = dm_channels {
                        for dm in &dms {
                            for r in &dm.recipients {
                                ui_state.users.insert(r.id.clone(), r.clone());
                            }
                        }
                        if ui_state.dm_channels.is_empty() && !dms.is_empty() {
                            ui_state.dm_channels = dms;
                        }
                    }
                    if let Some(rels) = relationships {
                        for r in &rels {
                            ui_state.users.insert(r.user.id.clone(), r.user.clone());
                        }
                        if ui_state.relationships.is_empty() && !rels.is_empty() {
                            ui_state.relationships = rels;
                        }
                    }
                    if let (None, Some(dm)) =
                        (&ui_state.selected_channel_id, ui_state.dm_channels.first())
                    {
                        let cid = dm.id.clone();
                        ui_state.selected_guild_id = None;
                        ui_state.selected_channel_id = Some(cid.clone());
                        if let Some(tok) = current_token.clone() {
                            let self_uid = ui_state
                                .self_user
                                .as_ref()
                                .map(|u| u.id.clone())
                                .unwrap_or_default();
                            fetch_channel_messages(
                                &rt_handle,
                                &proxy,
                                tok,
                                cid,
                                None,
                                false,
                                self_uid,
                            );
                        }
                    }
                    if !stripped_game_mode {
                        needs_redraw = true;
                    }
                }
                AppEvent::GuildChannelsLoaded { guild_id, channels } => {
                    if let Some(g) = ui_state.guilds.iter_mut().find(|g| g.id == guild_id) {
                        if g.channels.is_empty() && !channels.is_empty() {
                            g.channels = channels;
                        }
                        let need_select = ui_state.selected_guild_id.as_deref()
                            == Some(guild_id.as_str())
                            && ui_state.selected_channel_id.is_none();
                        if need_select {
                            let target_ch = g
                                .channels
                                .iter()
                                .find(|c| {
                                    c.kind == 0
                                        && matches!(
                                            c.name.to_ascii_lowercase().as_str(),
                                            "general" | "chat" | "lobby" | "main"
                                        )
                                })
                                .or_else(|| g.channels.iter().find(|c| c.kind == 0))
                                .or_else(|| g.channels.iter().find(|c| c.is_text_like()));
                            if let Some(ch) = target_ch {
                                let cid = ch.id.clone();
                                ui_state.selected_channel_id = Some(cid.clone());
                                ui_state
                                    .last_channel_by_guild
                                    .insert(guild_id.clone(), cid.clone());
                                if let Some(tok) = current_token.clone() {
                                    let self_uid = ui_state
                                        .self_user
                                        .as_ref()
                                        .map(|u| u.id.clone())
                                        .unwrap_or_default();
                                    ui_state.loading_channels.insert(cid.clone());
                                    fetch_channel_messages(
                                        &rt_handle,
                                        &proxy,
                                        tok,
                                        cid,
                                        None,
                                        false,
                                        self_uid,
                                    );
                                }
                            }
                        }
                    }
                    if !stripped_game_mode {
                        needs_redraw = true;
                    }
                }
                AppEvent::RemoteAuth(qr_ev) => {
                    match qr_ev {
                        RemoteAuthEvent::QrReady(matrix) => {
                            ui_state.qr_matrix = Some(matrix);
                            ui_state.qr_status =
                                "Ready to scan with Discord mobile app.".to_string();
                        }
                        RemoteAuthEvent::Scanned { username } => {
                            ui_state.qr_status =
                                format!("Scanned by @{username} — confirm on your phone...");
                        }
                        RemoteAuthEvent::TokenReceived(token) => {
                            ui_state.login_busy = true;
                            ui_state.login_status =
                                Some("Signed in via QR! Loading account...".to_string());
                            let px = proxy.clone();
                            rt_handle.spawn(async move {
                                let res = api::fetch_me(&token).await;
                                let _ = px.send_event(AppEvent::TokenVerified { token, result: res });
                            });
                        }
                        RemoteAuthEvent::Failed(e) => {
                            ui_state.qr_matrix = None;
                            ui_state.qr_status = format!("QR auth status: {e}");
                        }
                    }
                    needs_redraw = true;
                }
                AppEvent::LoginOutcome(outcome) => {
                    ui_state.login_busy = false;
                    match outcome {
                        LoginOutcome::Success(token) => {
                            ui_state.login_status = Some("Verified! Loading Discord...".to_string());
                            ui_state.login_error = None;
                            ui_state.login_mfa_ticket = None;
                            let px = proxy.clone();
                            rt_handle.spawn(async move {
                                let r = api::fetch_me(&token).await;
                                let _ = px.send_event(AppEvent::TokenVerified { token, result: r });
                            });
                        }
                        LoginOutcome::MfaRequired { ticket } => {
                            ui_state.login_mfa_ticket = Some(ticket);
                            ui_state.login_error = None;
                            ui_state.login_status = Some("Enter your 6-digit 2FA code.".to_string());
                        }
                        LoginOutcome::CaptchaRequired => {
                            ui_state.login_needs_captcha = true;
                            ui_state.login_error = Some(
                                "Discord requested a captcha check. The recommended official sign-in is the QR code; you can also continue in the deferred Discord Login window."
                                    .to_string(),
                            );
                        }
                        LoginOutcome::Error(e) => {
                            ui_state.login_error = Some(e);
                        }
                    }
                    needs_redraw = true;
                }
                AppEvent::MfaResult(res) => {
                    ui_state.login_busy = false;
                    match res {
                        Ok(token) => {
                            ui_state.login_mfa_ticket = None;
                            ui_state.login_status = Some("2FA verified! Loading Discord...".to_string());
                            let px = proxy.clone();
                            rt_handle.spawn(async move {
                                let r = api::fetch_me(&token).await;
                                let _ = px.send_event(AppEvent::TokenVerified { token, result: r });
                            });
                        }
                        Err(e) => {
                            ui_state.login_error = Some(e);
                        }
                    }
                    needs_redraw = true;
                }
                AppEvent::CaptchaTokenCaptured(token) => {
                    if let Some(ref pop) = popup_webview {
                        if pop.kind == PopupKind::CaptchaLogin {
                            popup_webview = None;
                            trim_process_tree_memory();
                        }
                    }
                    let px = proxy.clone();
                    rt_handle.spawn(async move {
                        let r = api::fetch_me(&token).await;
                        let _ = px.send_event(AppEvent::TokenVerified { token, result: r });
                    });
                }
                AppEvent::TokenVerified { token, result } => {
                    ui_state.login_busy = false;
                    match result {
                        Ok(user) => {
                            if let Some(qr) = remote_auth.take() {
                                qr.stop();
                            }
                            let pending = accounts.create_pending_profile();
                            let pid = pending.profile_id.clone();
                            accounts.record_authenticated_account(
                                &pid,
                                AuthenticatedAccount {
                                    discord_user_id: user.id.clone(),
                                    username: user.username.clone(),
                                    global_name: user.global_name.clone(),
                                    avatar_hash: user.avatar.clone(),
                                    token: Some(token.clone()),
                                },
                            );
                            let _ = accounts.save_to(&base_dir);

                            current_profile_id = accounts.active_profile_id.clone();
                            current_token = Some(token.clone());
                            ui_state.self_user = Some(user.clone());
                            ui_state.edit_display_name = user.display_name().to_string();
                            ui_state.show_login = false;
                            ui_state.login_password.clear();
                            ui_state.login_token_input.clear();
                            ui_state.login_error = None;
                            ui_state.login_status = None;
                            ui_state.guilds.clear();
                            ui_state.guild_folders.clear();
                            ui_state.expanded_folders.clear();
                            ui_state.dm_channels.clear();
                            ui_state.messages.clear();
                            ui_state.channel_errors.clear();
                            ui_state.loading_channels.clear();
                            ui_state.last_channel_by_guild.clear();
                            prefetched_channels.clear();

                            start_gateway(
                                &token,
                                &mut gateway,
                                &mut ui_state,
                                &rt_handle,
                                &proxy,
                                config.game_mode.alert_on_everyone,
                            );
                        }
                        Err(e) => {
                            ui_state.login_error = Some(format!("Account verification failed: {e}"));
                        }
                    }
                    needs_redraw = true;
                }
                AppEvent::MessagesLoaded {
                    channel_id,
                    result,
                    prepend,
                } => {
                    ui_state.loading_channels.remove(&channel_id);
                    match result {
                        Ok(messages) => {
                            ui_state.channel_errors.remove(&channel_id);
                            for m in &messages {
                                ui_state.users.insert(m.author.id.clone(), m.author.clone());
                            }
                            let entry = ui_state.messages.entry(channel_id.clone()).or_default();
                            if prepend {
                                let mut combined = messages;
                                combined.append(entry);
                                if combined.len() > 250 {
                                    combined.truncate(250);
                                }
                                *entry = combined;
                            } else {
                                *entry = messages;
                                if ui_state.selected_channel_id.as_deref()
                                    == Some(channel_id.as_str())
                                {
                                    ui_state.scroll_to_bottom = true;
                                }
                            }
                        }
                        Err(err) => {
                            if !prepend {
                                ui_state.channel_errors.insert(channel_id, err);
                            } else {
                                ui_state.notify_banner(format!("Could not load older messages: {err}"));
                            }
                        }
                    }
                    needs_redraw = true;
                }
                AppEvent::MessageSent { channel_id, message } => {
                    ui_state.users.insert(message.author.id.clone(), message.author.clone());
                    let messages = ui_state.messages.entry(channel_id.clone()).or_default();
                    if !messages.iter().any(|existing| existing.id == message.id) {
                        messages.push(message);
                        if messages.len() > 250 {
                            let excess = messages.len() - 250;
                            messages.drain(0..excess);
                        }
                    }
                    if ui_state.selected_channel_id.as_deref() == Some(channel_id.as_str()) {
                        ui_state.scroll_to_bottom = true;
                    }
                    needs_redraw = true;
                }
                AppEvent::AttachmentPicked(path) => {
                    if let Some(path) = path {
                        ui_state.pending_attachment = Some(path);
                        needs_redraw = true;
                    }
                }
                AppEvent::ProfileLoaded { user_id, result } => {
                    if let Some(ref mut active) = ui_state.active_profile {
                        if active.user.id == user_id {
                            match result {
                                Ok(mut fetched) => {
                                    if fetched.guild_roles.is_empty()
                                        && !active.guild_roles.is_empty()
                                    {
                                        fetched.guild_roles = active.guild_roles.clone();
                                    }
                                    *active = fetched;
                                }
                                Err(e) => {
                                    active.loading = false;
                                    active.error = Some(e);
                                }
                            }
                            needs_redraw = true;
                        }
                    }
                }
                AppEvent::DmOpened(res) => {
                    match res {
                        Ok(ch) => {
                            let cid = ch.id.clone();
                            if !ui_state.dm_channels.iter().any(|c| c.id == cid) {
                                ui_state.dm_channels.insert(0, ch);
                            }
                            ui_state.selected_guild_id = None;
                            ui_state.selected_channel_id = Some(cid.clone());
                            ui_state.main_view = MainView::Chat;
                            ui_state.scroll_to_bottom = true;
                            if let Some(tok) = current_token.clone() {
                                fetch_channel_messages(
                                    &rt_handle,
                                    &proxy,
                                    tok,
                                    cid,
                                    None,
                                    false,
                                    ui_state
                                        .self_user
                                        .as_ref()
                                        .map(|u| u.id.clone())
                                        .unwrap_or_default(),
                                );
                            }
                        }
                        Err(e) => ui_state.notify_banner(format!("Could not open DM: {e}")),
                    }
                    needs_redraw = true;
                }
                AppEvent::PinsLoaded { result } => {
                    ui_state.pins_loading = false;
                    match result {
                        Ok(ms) => ui_state.pins_messages = ms,
                        Err(e) => ui_state.notify_banner(format!("Pins error: {e}")),
                    }
                    needs_redraw = true;
                }
                AppEvent::SearchLoaded(res) => {
                    ui_state.search_loading = false;
                    match res {
                        Ok(ms) => ui_state.search_results = ms,
                        Err(e) => ui_state.notify_banner(format!("Search error: {e}")),
                    }
                    needs_redraw = true;
                }
                AppEvent::QuestsLoaded(res) => {
                    ui_state.quests_loading = false;
                    match res {
                        Ok(qs) => {
                            ui_state.quests = qs;
                            ui_state.quests_error = None;
                        }
                        Err(e) => ui_state.quests_error = Some(e),
                    }
                    needs_redraw = true;
                }
                AppEvent::OwnProfileSaved(res) => {
                    ui_state.edit_profile_status = Some(match res {
                        Ok(()) => "Profile updated on Discord!".to_string(),
                        Err(e) => format!("Failed: {e}"),
                    });
                    needs_redraw = true;
                }
            },

            Event::MainEventsCleared
                if !stripped_game_mode && (needs_redraw || now >= next_repaint_at) =>
            {
                needs_redraw = false;
                let phys = main_window.inner_size();
                if phys.width > 0 && phys.height > 0 {
                    let scale = main_window.scale_factor() as f32;
                    let logical_w = phys.width as f32 / scale;
                    let logical_h = phys.height as f32 / scale;

                    let mut raw_input = RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            Pos2::ZERO,
                            vec2(logical_w, logical_h),
                        )),
                        time: Some(start_instant.elapsed().as_secs_f64()),
                        modifiers: modifiers_from_tao(current_modifiers),
                        events: std::mem::take(&mut pending_events),
                        ..Default::default()
                    };
                    raw_input.viewports.insert(
                        ViewportId::ROOT,
                        ViewportInfo {
                            native_pixels_per_point: Some(scale),
                            focused: Some(window_focused),
                            ..Default::default()
                        },
                    );

                    let img_px = proxy.clone();
                    let on_image = move |dec: DecodedImage| {
                        let _ = img_px.send_event(AppEvent::ImageReady(dec));
                    };

                    let mut emitted_actions = Vec::new();
                    let full_output = egui_ctx.run(raw_input, |ctx| {
                        emitted_actions = render_app(
                            ctx,
                            &mut ui_state,
                            &mut config,
                            &accounts,
                            &mut images,
                            &rt_handle,
                            &on_image,
                        );
                    });

                    for cmd in &full_output.platform_output.commands {
                        match cmd {
                            OutputCommand::CopyText(txt) => write_clipboard_text(txt),
                            OutputCommand::OpenUrl(ou) => open_external_url(&ou.url),
                            _ => {}
                        }
                    }

                    // Rasterize & blit via pure Win32 GDI (zero GPU driver RAM bloat!)
                    let primitives =
                        egui_ctx.tessellate(full_output.shapes, full_output.pixels_per_point);
                    renderer.apply_textures_delta(&full_output.textures_delta);
                    renderer.paint_and_present(
                        main_hwnd,
                        phys.width,
                        phys.height,
                        full_output.pixels_per_point,
                        ui_state.theme.bg_primary,
                        &primitives,
                    );
                    renderer.free_textures(&full_output.textures_delta);

                    for action in emitted_actions {
                        execute_ui_action(
                            action,
                            target,
                            &mut ui_state,
                            &mut config,
                            &mut accounts,
                            &mut current_token,
                            &mut current_profile_id,
                            &mut gateway,
                            &mut remote_auth,
                            &mut popup_webview,
                            &mut renderer,
                            &mut images,
                            &mut stripped_game_mode,
                            &mut prefetched_channels,
                            &rt_handle,
                            &proxy,
                            &base_dir,
                            &main_window,
                            main_hwnd,
                        );
                        needs_redraw = true;
                    }

                    let delay = full_output
                        .viewport_output
                        .get(&ViewportId::ROOT)
                        .map(|v| v.repaint_delay)
                        .unwrap_or(Duration::from_secs(1));
                    let clamped = delay.clamp(Duration::from_millis(16), Duration::from_secs(2));
                    next_repaint_at = Instant::now() + clamped;
                }
            }
            _ => {}
        }

        if *control_flow != ControlFlow::Exit {
            if stripped_game_mode {
                *control_flow = ControlFlow::Wait;
            } else if let Some(lost_at) = focus_lost_at {
                let target_t =
                    lost_at + Duration::from_millis(config.game_mode.hibernate_delay_ms);
                *control_flow = ControlFlow::WaitUntil(target_t.min(next_repaint_at));
            } else if needs_redraw {
                *control_flow = ControlFlow::Poll;
            } else {
                *control_flow = ControlFlow::WaitUntil(next_repaint_at);
            }
        }
    });
}

fn spawn_rest_hydration(
    rt: &tokio::runtime::Handle,
    proxy: &EventLoopProxy<AppEvent>,
    token: String,
) {
    let px = proxy.clone();
    rt.spawn(async move {
        let (me, guilds, folders, dms, rels) = tokio::join!(
            api::fetch_me(&token),
            api::fetch_guilds(&token),
            api::fetch_guild_folders(&token),
            api::fetch_dm_channels(&token),
            api::fetch_relationships(&token),
        );
        let _ = px.send_event(AppEvent::RestHydrated {
            self_user: me.ok(),
            guilds: guilds.ok(),
            guild_folders: folders.ok(),
            dm_channels: dms.ok(),
            relationships: rels.ok(),
        });
    });
}

fn fetch_channel_messages(
    rt: &tokio::runtime::Handle,
    proxy: &EventLoopProxy<AppEvent>,
    token: String,
    channel_id: String,
    before_id: Option<String>,
    prepend: bool,
    self_uid: String,
) {
    let px = proxy.clone();
    rt.spawn(async move {
        let result =
            api::fetch_messages(&token, &channel_id, before_id.as_deref(), 50, &self_uid).await;
        let _ = px.send_event(AppEvent::MessagesLoaded {
            channel_id,
            result,
            prepend,
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn handle_gateway_event(
    ev: GatewayEvent,
    ui: &mut BuffCordUiState,
    config: &BuffCordConfig,
    accounts: &mut AccountStore,
    profile_id: Option<&str>,
    token: Option<&str>,
    base_dir: &std::path::Path,
    main_hwnd: isize,
    window_focused: bool,
    stripped_game_mode: bool,
    rt: &tokio::runtime::Handle,
    proxy: &EventLoopProxy<AppEvent>,
) {
    match ev {
        GatewayEvent::Status(s) => {
            ui.gateway_status = s;
        }
        GatewayEvent::Ready(snap) => {
            ui.gateway_status = "Connected".to_string();
            ui.self_user = Some(snap.self_user.clone());
            ui.edit_display_name = snap.self_user.display_name().to_string();
            if let Some(pid) = profile_id {
                accounts.record_authenticated_account(
                    pid,
                    AuthenticatedAccount {
                        discord_user_id: snap.self_user.id.clone(),
                        username: snap.self_user.username.clone(),
                        global_name: snap.self_user.global_name.clone(),
                        avatar_hash: snap.self_user.avatar.clone(),
                        token: None,
                    },
                );
                let _ = accounts.save_to(base_dir);
            }
            ui.users.extend(snap.users);
            ui.users
                .insert(snap.self_user.id.clone(), snap.self_user.clone());
            ui.presences.extend(snap.presences);
            if !snap.guilds.is_empty() {
                ui.guilds = snap.guilds;
            }
            if !snap.guild_folders.is_empty() {
                ui.guild_folders = snap.guild_folders;
            }
            if !snap.dm_channels.is_empty() {
                ui.dm_channels = snap.dm_channels;
            }
            if !snap.relationships.is_empty() {
                ui.relationships = snap.relationships;
            }

            let mut rs = ReadStateTracker::default();
            for (cid, (last_id, mentions)) in snap.read_states {
                if let Some(lid) = last_id {
                    rs.last_read_id.insert(cid.clone(), lid);
                }
                if mentions > 0 {
                    rs.mention_counts.insert(cid.clone(), mentions);
                    rs.unread_channels.insert(cid);
                }
            }
            ui.read_state = rs;

            if ui.selected_channel_id.is_none() {
                if let Some(dm) = ui.dm_channels.first() {
                    ui.selected_guild_id = None;
                    ui.selected_channel_id = Some(dm.id.clone());
                } else if let Some(g) = ui.guilds.first() {
                    if let Some(ch) = g.channels.iter().find(|c| c.kind == 0).or_else(|| g.channels.iter().find(|c| c.is_text_like())) {
                        ui.selected_guild_id = Some(g.id.clone());
                        ui.selected_channel_id = Some(ch.id.clone());
                    }
                }
            }
            // Only fetch messages on READY if the active channel isn't already populated
            // (prevents visible feed refresh/scroll jumps if Gateway reconnects!)
            if let (Some(cid), Some(tok)) = (ui.selected_channel_id.clone(), token) {
                if !ui.messages.contains_key(&cid) && !ui.loading_channels.contains(&cid) {
                    ui.loading_channels.insert(cid.clone());
                    fetch_channel_messages(
                        rt,
                        proxy,
                        tok.to_string(),
                        cid,
                        None,
                        false,
                        snap.self_user.id,
                    );
                }
            }
        }
        GatewayEvent::GuildFoldersUpdated(folders) => {
            if !folders.is_empty() {
                ui.guild_folders = folders;
            }
        }
        GatewayEvent::MessageCreate { message, ping } => {
            let message = *message;
            let cid = message.channel_id.clone();
            let mid = message.id.clone();
            let is_active_ch = ui.selected_channel_id.as_deref() == Some(cid.as_str());
            let is_mine = ui
                .self_user
                .as_ref()
                .is_some_and(|u| u.id == message.author.id);

            ui.users
                .insert(message.author.id.clone(), message.author.clone());
            if let Some(typers) = ui.typing_users.get_mut(&cid) {
                typers.retain(|(uid, _, _)| uid != &message.author.id);
            }

            let entry = ui.messages.entry(cid.clone()).or_default();
            if !entry.iter().any(|m| m.id == mid) {
                entry.push(message);
                if entry.len() > 200 {
                    let drop_n = entry.len() - 200;
                    entry.drain(0..drop_n);
                }
            }

            if let Some(idx) = ui.dm_channels.iter().position(|c| c.id == cid) {
                let mut ch = ui.dm_channels.remove(idx);
                ch.last_message_id = Some(mid.clone());
                ui.dm_channels.insert(0, ch);
            }
            if !is_mine {
                ui.read_state
                    .note_incoming(&cid, &mid, is_active_ch && window_focused, ping.is_some());
            }

            if let Some(p) = ping {
                let should_alert = stripped_game_mode || !window_focused || !is_active_ch;
                if should_alert {
                    trigger_ping_alert(&p, config, base_dir, main_hwnd);
                }
            }
        }
        GatewayEvent::MessageUpdate {
            channel_id,
            message_id,
            content,
            edited_timestamp,
            embeds,
            components,
        } => {
            if let Some(list) = ui.messages.get_mut(&channel_id) {
                if let Some(m) = list.iter_mut().find(|m| m.id == message_id) {
                    if let Some(c) = content {
                        m.content = c;
                    }
                    if edited_timestamp.is_some() {
                        m.edited_timestamp = edited_timestamp;
                    }
                    if let Some(embs) = embeds {
                        m.embeds = embs;
                    }
                    if let Some(comps) = components {
                        m.components = comps;
                    }
                }
            }
        }
        GatewayEvent::MessageDelete {
            channel_id,
            message_id,
        } => {
            if let Some(list) = ui.messages.get_mut(&channel_id) {
                if config.is_plugin_enabled("message_logger") {
                    if let Some(m) = list.iter_mut().find(|m| m.id == message_id) {
                        m.deleted_locally = true;
                    }
                } else {
                    list.retain(|m| m.id != message_id);
                }
            }
        }
        GatewayEvent::ReactionDelta {
            channel_id,
            message_id,
            emoji_name,
            emoji_id,
            user_id,
            added,
        } => {
            let is_me = ui.self_user.as_ref().is_some_and(|u| u.id == user_id);
            if let Some(list) = ui.messages.get_mut(&channel_id) {
                if let Some(m) = list.iter_mut().find(|m| m.id == message_id) {
                    if let Some(r) = m
                        .reactions
                        .iter_mut()
                        .find(|r| r.emoji_name == emoji_name && r.emoji_id == emoji_id)
                    {
                        if added {
                            r.count += 1;
                            if is_me {
                                r.me = true;
                            }
                        } else {
                            r.count = r.count.saturating_sub(1);
                            if is_me {
                                r.me = false;
                            }
                        }
                    } else if added {
                        m.reactions.push(discord::DiscordReaction {
                            emoji_name,
                            emoji_id,
                            count: 1,
                            me: is_me,
                        });
                    }
                    m.reactions.retain(|r| r.count > 0);
                }
            }
        }
        GatewayEvent::TypingStart {
            channel_id,
            user_id,
            username,
        } => {
            if ui.self_user.as_ref().is_some_and(|u| u.id == user_id) {
                return;
            }
            let resolved = username
                .or_else(|| ui.users.get(&user_id).map(|u| u.display_name().to_string()))
                .unwrap_or_else(|| "Someone".to_string());
            let entry = ui.typing_users.entry(channel_id).or_default();
            entry.retain(|(uid, _, _)| uid != &user_id);
            entry.push((user_id, resolved, Instant::now()));
        }
        GatewayEvent::PresenceUpdate { user_id, presence } => {
            ui.presences.insert(user_id, presence);
        }
        GatewayEvent::VoiceStateUpdate {
            guild_id,
            channel_id,
            user_id,
            user,
        } => {
            if let Some(u) = user {
                ui.users.insert(u.id.clone(), u);
            }
            if let Some(g) = ui.guilds.iter_mut().find(|g| g.id == guild_id) {
                for members in g.voice_members.values_mut() {
                    members.retain(|id| id != &user_id);
                }
                if let Some(cid) = channel_id {
                    g.voice_members.entry(cid).or_default().push(user_id);
                }
            }
        }
        GatewayEvent::MemberListUpdate {
            guild_id,
            rows,
            users,
            presences,
        } => {
            for u in users {
                ui.users.insert(u.id.clone(), u);
            }
            for (uid, p) in presences {
                ui.presences.insert(uid, p);
            }
            ui.member_lists.insert(guild_id, rows);
        }
        GatewayEvent::ChannelUpsert(ch) => {
            let ch = *ch;
            if let Some(gid) = &ch.guild_id {
                if let Some(g) = ui.guilds.iter_mut().find(|g| &g.id == gid) {
                    if let Some(existing) = g.channels.iter_mut().find(|c| c.id == ch.id) {
                        *existing = ch;
                    } else {
                        g.channels.push(ch);
                    }
                }
            } else if let Some(existing) = ui.dm_channels.iter_mut().find(|c| c.id == ch.id) {
                *existing = ch;
            } else {
                ui.dm_channels.insert(0, ch);
            }
        }
        GatewayEvent::ChannelDelete {
            guild_id,
            channel_id,
        } => {
            if let Some(gid) = guild_id {
                if let Some(g) = ui.guilds.iter_mut().find(|g| g.id == gid) {
                    g.channels.retain(|c| c.id != channel_id);
                }
            } else {
                ui.dm_channels.retain(|c| c.id != channel_id);
            }
        }
        GatewayEvent::AuthRejected => {
            ui.gateway_status = "Session expired".to_string();
            ui.show_login = true;
            ui.login_error = Some("Your Discord session expired. Please sign in again.".to_string());
        }
    }
}

fn trigger_ping_alert(
    ping: &PingNotification,
    config: &BuffCordConfig,
    base_dir: &std::path::Path,
    main_hwnd: isize,
) {
    if config.game_mode.play_ping_sound {
        play_ping_sound();
    }
    if config.game_mode.show_toast_notifications {
        let title = if ping.guild_id.is_none() {
            format!("DM from {}", ping.author)
        } else {
            format!("{} ({})", ping.author, ping.context_label)
        };
        show_ping_toast(&title, &ping.preview, base_dir);
    }
    if config.game_mode.flash_taskbar_on_ping {
        flash_taskbar_window(main_hwnd);
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_ui_action(
    action: UiAction,
    target: &EventLoopWindowTarget<AppEvent>,
    ui: &mut BuffCordUiState,
    config: &mut BuffCordConfig,
    accounts: &mut AccountStore,
    current_token: &mut Option<String>,
    current_profile_id: &mut Option<String>,
    gateway: &mut Option<GatewayHandle>,
    remote_auth: &mut Option<RemoteAuthHandle>,
    popup_webview: &mut Option<PopupWebView>,
    renderer: &mut GdiEguiRenderer,
    images: &mut ImageCache,
    stripped_game_mode: &mut bool,
    prefetched_channels: &mut HashSet<String>,
    rt: &tokio::runtime::Handle,
    proxy: &EventLoopProxy<AppEvent>,
    base_dir: &std::path::Path,
    main_window: &Window,
    main_hwnd: isize,
) {
    let self_uid = ui
        .self_user
        .as_ref()
        .map(|u| u.id.clone())
        .unwrap_or_default();

    match action {
        UiAction::SubmitEmailLogin { email, password } => {
            let px = proxy.clone();
            rt.spawn(async move {
                let res = api::login_email_password(&email, &password).await;
                let _ = px.send_event(AppEvent::LoginOutcome(res));
            });
        }
        UiAction::SubmitMfaCode { ticket, code } => {
            let px = proxy.clone();
            rt.spawn(async move {
                let res = api::login_mfa_totp(&ticket, &code).await;
                let _ = px.send_event(AppEvent::MfaResult(res));
            });
        }
        UiAction::SubmitTokenLogin(token) => {
            let px = proxy.clone();
            rt.spawn(async move {
                let res = api::fetch_me(&token).await;
                let _ = px.send_event(AppEvent::TokenVerified { token, result: res });
            });
        }
        UiAction::RefreshQrLogin => {
            if let Some(old) = remote_auth.take() {
                old.stop();
            }
            ui.qr_matrix = None;
            ui.qr_status = "Generating fresh Discord QR code...".to_string();
            let px = proxy.clone();
            *remote_auth = Some(spawn_qr_login(rt, move |ev| {
                let _ = px.send_event(AppEvent::RemoteAuth(ev));
            }));
        }
        UiAction::OpenCaptchaLoginWindow => {
            // Defer WebView2 creation into its own Tao user event, not the egui redraw callback.
            // Creating a native child window while that callback is borrowed can re-enter WndProc.
            let _ = proxy.send_event(AppEvent::OpenCaptchaPopup);
        }
        UiAction::StartAddAccount => {
            ui.show_login = true;
            ui.login_tab = LoginTab::QrCode;
            ui.login_error = None;
            ui.login_status = None;
            if let Some(old) = remote_auth.take() {
                old.stop();
            }
            let px = proxy.clone();
            *remote_auth = Some(spawn_qr_login(rt, move |ev| {
                let _ = px.send_event(AppEvent::RemoteAuth(ev));
            }));
        }
        UiAction::FactoryReset => {
            // 1. Stop all active network sessions & destroy any on-demand WebView2 window first
            //    so no profile directory files are locked on Windows before deleting disk data.
            if let Some(old) = gateway.take() {
                old.stop();
            }
            if let Some(old) = remote_auth.take() {
                old.stop();
            }
            *popup_webview = None;

            // 2. Wipe all in-memory caches, textures, credentials & session state
            images.clear_all();
            renderer.release_surface();
            prefetched_channels.clear();
            *current_token = None;
            *current_profile_id = None;
            *stripped_game_mode = false;

            // 3. Completely wipe %LOCALAPPDATA%\BuffCord and HKCU Toast AUMID registration
            remove_windows_toast_aumid();
            factory_reset_data_dir(base_dir);
            register_windows_toast_aumid(base_dir);

            // 4. Reset config, accounts, theme, window size & UI state back to fresh out-of-the-box defaults
            *config = BuffCordConfig::default();
            *accounts = AccountStore::default();
            main_window.set_inner_size(LogicalSize::new(
                config.window_width as f64,
                config.window_height as f64,
            ));

            *ui = BuffCordUiState::new(APP_VERSION, config, false);
            ui.login_status = Some(
                "BuffCord factory reset complete — all local accounts, settings, QuickCSS, profiles, and cache were wiped."
                    .to_string(),
            );

            // 5. Start fresh QR auth on the clean Login screen and trim working-set RAM
            let px = proxy.clone();
            *remote_auth = Some(spawn_qr_login(rt, move |ev| {
                let _ = px.send_event(AppEvent::RemoteAuth(ev));
            }));
            trim_process_tree_memory();
            ui.ram = measure_process_tree_memory();
        }
        UiAction::SwitchAccount(pid) => {
            if let Some(acc) = accounts.switch_to(&pid).cloned() {
                let _ = accounts.save_to(base_dir);
                if let Some(tok) = acc.decrypt_token() {
                    *current_profile_id = Some(pid.clone());
                    *current_token = Some(tok.clone());
                    ui.show_login = false;
                    ui.guilds.clear();
                    ui.guild_folders.clear();
                    ui.expanded_folders.clear();
                    ui.dm_channels.clear();
                    ui.messages.clear();
                    ui.channel_errors.clear();
                    ui.loading_channels.clear();
                    ui.last_channel_by_guild.clear();
                    ui.member_lists.clear();
                    ui.selected_guild_id = None;
                    ui.selected_channel_id = None;
                    prefetched_channels.clear();

                    if config.is_plugin_enabled("turbo_cache") {
                        if let Some(cached) = DiskStateCache::load(base_dir, &pid) {
                            ui.self_user = cached.self_user;
                            ui.guilds = cached.guilds;
                            ui.guild_folders = cached.guild_folders;
                            ui.dm_channels = cached.dm_channels;
                            ui.messages = cached.recent_messages;
                            ui.selected_guild_id = cached.last_guild_id;
                            ui.selected_channel_id = cached.last_channel_id;
                        }
                    }

                    if let Some(old) = gateway.take() {
                        old.stop();
                    }
                    ui.gateway_status = "Switching account...".to_string();
                    spawn_rest_hydration(rt, proxy, tok.clone());
                    let px = proxy.clone();
                    *gateway = Some(spawn_gateway(
                        rt,
                        tok,
                        config.game_mode.alert_on_everyone,
                        move |ev| {
                            let _ = px.send_event(AppEvent::Gateway(ev));
                        },
                    ));
                }
            }
        }
        UiAction::RemoveAccount(pid) => {
            let was_active = current_profile_id.as_deref() == Some(pid.as_str());
            accounts.remove_account(base_dir, &pid);
            let _ = accounts.save_to(base_dir);
            if was_active {
                if let Some(next_id) = accounts.active_profile_id.clone() {
                    execute_ui_action(
                        UiAction::SwitchAccount(next_id),
                        target,
                        ui,
                        config,
                        accounts,
                        current_token,
                        current_profile_id,
                        gateway,
                        remote_auth,
                        popup_webview,
                        renderer,
                        images,
                        stripped_game_mode,
                        prefetched_channels,
                        rt,
                        proxy,
                        base_dir,
                        main_window,
                        main_hwnd,
                    );
                } else {
                    if let Some(old) = gateway.take() {
                        old.stop();
                    }
                    *current_token = None;
                    *current_profile_id = None;
                    ui.self_user = None;
                    ui.guilds.clear();
                    ui.dm_channels.clear();
                    ui.messages.clear();
                    ui.show_login = true;
                }
            }
        }
        UiAction::FetchGuildChannels(guild_id) => {
            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    if let Ok(channels) = api::fetch_guild_channels(&tok, &guild_id).await {
                        let _ = px.send_event(AppEvent::GuildChannelsLoaded { guild_id, channels });
                    }
                });
            }
        }
        UiAction::SelectChannel {
            guild_id,
            channel_id,
        } => {
            let last_id = ui
                .messages
                .get(&channel_id)
                .and_then(|ms| ms.last())
                .map(|m| m.id.clone());
            ui.read_state.mark_read(&channel_id, last_id.as_deref());

            if let (Some(gid), Some(gw)) = (&guild_id, gateway.as_ref()) {
                gw.subscribe_guild(gid.clone(), channel_id.clone());
            }

            if let Some(tok) = current_token.clone() {
                if let Some(lid) = last_id {
                    let tok_c = tok.clone();
                    let cid_c = channel_id.clone();
                    rt.spawn(async move {
                        api::ack_message(&tok_c, &cid_c, &lid).await;
                    });
                }

                ui.channel_errors.remove(&channel_id);
                if !ui.messages.contains_key(&channel_id) {
                    ui.loading_channels.insert(channel_id.clone());
                }
                fetch_channel_messages(rt, proxy, tok, channel_id, None, false, self_uid);
            }
        }
        UiAction::PrefetchChannel(channel_id) => {
            if prefetched_channels.insert(channel_id.clone()) {
                if let Some(tok) = current_token.clone() {
                    fetch_channel_messages(rt, proxy, tok, channel_id, None, false, self_uid);
                }
            }
        }
        UiAction::LoadOlderMessages {
            channel_id,
            before_id,
        } => {
            if let Some(tok) = current_token.clone() {
                fetch_channel_messages(
                    rt,
                    proxy,
                    tok,
                    channel_id,
                    Some(before_id),
                    true,
                    self_uid,
                );
            }
        }
        UiAction::SendMessage {
            channel_id,
            content,
            reply_to,
            ping_reply,
            attachment,
        } => {
            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    let file_tuple = attachment.and_then(|p| {
                        let name = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("attachment.bin")
                            .to_string();
                        std::fs::read(&p).ok().map(|bytes| (name, bytes))
                    });
                    match api::send_message(
                        &tok,
                        &channel_id,
                        &content,
                        reply_to.as_deref(),
                        ping_reply,
                        file_tuple,
                        &self_uid,
                    )
                    .await
                    {
                        Ok(message) => {
                            let _ = px.send_event(AppEvent::MessageSent { channel_id, message });
                        }
                        Err(e) => {
                            let _ = px.send_event(AppEvent::BannerNotice(format!("Send failed: {e}")));
                        }
                    }
                });
            }
        }
        UiAction::EditMessage {
            channel_id,
            message_id,
            content,
        } => {
            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    if let Err(e) = api::edit_message(&tok, &channel_id, &message_id, &content).await
                    {
                        let _ = px.send_event(AppEvent::BannerNotice(format!("Edit failed: {e}")));
                    }
                });
            }
        }
        UiAction::DeleteMessage {
            channel_id,
            message_id,
        } => {
            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    if let Err(e) = api::delete_message(&tok, &channel_id, &message_id).await {
                        let _ =
                            px.send_event(AppEvent::BannerNotice(format!("Delete failed: {e}")));
                    }
                });
            }
        }
        UiAction::ToggleReaction {
            channel_id,
            message_id,
            emoji_key,
            add,
        } => {
            if let Some(tok) = current_token.clone() {
                rt.spawn(async move {
                    let _ =
                        api::toggle_reaction(&tok, &channel_id, &message_id, &emoji_key, add).await;
                });
            }
        }
        UiAction::TriggerTyping(channel_id) => {
            if let Some(tok) = current_token.clone() {
                rt.spawn(async move {
                    api::trigger_typing(&tok, &channel_id).await;
                });
            }
        }
        UiAction::PickAttachmentFile => {
            // The native common-file dialog pumps Win32 messages. Keep it off Tao's UI thread to
            // avoid re-entering the event-loop callback (the same class of crash as ShellExecuteW).
            let px = proxy.clone();
            rt.spawn_blocking(move || {
                // Use an unowned dialog on the worker: cross-thread owner HWND messages could
                // still synchronously re-enter Tao's main-window WndProc.
                let path = pick_open_file(0);
                let _ = px.send_event(AppEvent::AttachmentPicked(path));
            });
        }
        UiAction::OpenUserProfile { user_id, guild_id } => {
            // Instant non-blank population from local cache, then enrich from Discord REST!
            let base_user = ui.users.get(&user_id).cloned().unwrap_or(DiscordUser {
                id: user_id.clone(),
                username: format!("user_{}", safe_prefix(&user_id, 6)),
                global_name: None,
                avatar: None,
                banner: None,
                accent_color: None,
                bot: false,
                public_flags: 0,
            });
            let (nick, roles) = guild_id
                .as_deref()
                .and_then(|gid| ui.guilds.iter().find(|g| g.id == gid))
                .map(|g| {
                    let nick = g.member_nicks.get(&user_id).cloned();
                    let mut rs: Vec<discord::DiscordRole> = g
                        .member_roles
                        .get(&user_id)
                        .map(|ids| {
                            ids.iter()
                                .filter_map(|id| g.roles.get(id).cloned())
                                .collect()
                        })
                        .unwrap_or_default();
                    rs.sort_by_key(|a| std::cmp::Reverse(a.position));
                    (nick, rs)
                })
                .unwrap_or((None, Vec::new()));

            ui.active_profile = Some(DiscordProfile {
                accent_color: base_user.accent_color,
                banner: base_user.banner.clone(),
                user: base_user,
                bio: String::new(),
                pronouns: String::new(),
                premium_since: None,
                guild_nick: nick,
                guild_joined_at: None,
                guild_roles: roles,
                mutual_guilds: Vec::new(),
                mutual_friends_count: 0,
                loading: true,
                error: None,
            });

            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                let uid_c = user_id.clone();
                let roles_map = guild_id
                    .as_deref()
                    .and_then(|gid| ui.guilds.iter().find(|g| g.id == gid))
                    .map(|g| g.roles.clone())
                    .unwrap_or_default();
                let guild_names: HashMap<String, String> = ui
                    .guilds
                    .iter()
                    .map(|g| (g.id.clone(), g.name.clone()))
                    .collect();
                rt.spawn(async move {
                    let res = api::fetch_user_profile(
                        &tok,
                        &uid_c,
                        guild_id.as_deref(),
                        roles_map,
                        guild_names,
                    )
                    .await;
                    let _ = px.send_event(AppEvent::ProfileLoaded {
                        user_id: uid_c,
                        result: res,
                    });
                });
            }
        }
        UiAction::OpenDmWithUser(uid) => {
            if let Some(existing) = ui
                .dm_channels
                .iter()
                .find(|c| c.recipients.len() == 1 && c.recipients[0].id == uid)
                .cloned()
            {
                ui.selected_guild_id = None;
                ui.selected_channel_id = Some(existing.id.clone());
                ui.main_view = MainView::Chat;
                ui.scroll_to_bottom = true;
                if let Some(tok) = current_token.clone() {
                    fetch_channel_messages(rt, proxy, tok, existing.id, None, false, self_uid);
                }
            } else if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    let res = api::open_dm(&tok, &uid).await;
                    let _ = px.send_event(AppEvent::DmOpened(res));
                });
            }
        }
        UiAction::AcceptFriend(uid) => {
            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    match api::accept_friend(&tok, &uid).await {
                        Ok(()) => {
                            let _ = px.send_event(AppEvent::BannerNotice(
                                "Friend request accepted.".to_string(),
                            ));
                        }
                        Err(e) => {
                            let _ = px.send_event(AppEvent::BannerNotice(format!("Failed: {e}")));
                        }
                    }
                });
            }
        }
        UiAction::RemoveRelationship(uid) => {
            ui.relationships.retain(|r| r.user.id != uid);
            if let Some(tok) = current_token.clone() {
                rt.spawn(async move {
                    let _ = api::remove_relationship(&tok, &uid).await;
                });
            }
        }
        UiAction::LoadPins(cid) => {
            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    let res = api::fetch_pins(&tok, &cid, &self_uid).await;
                    let _ = px.send_event(AppEvent::PinsLoaded { result: res });
                });
            }
        }
        UiAction::SearchMessages {
            guild_id,
            channel_id,
            query,
        } => {
            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    let res = api::search_messages(
                        &tok,
                        guild_id.as_deref(),
                        &channel_id,
                        &query,
                        &self_uid,
                    )
                    .await;
                    let _ = px.send_event(AppEvent::SearchLoaded(res));
                });
            }
        }
        UiAction::LoadQuests => {
            ui.quests_loading = true;
            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    let res = api::fetch_quests(&tok).await;
                    let _ = px.send_event(AppEvent::QuestsLoaded(res));
                });
            }
        }
        UiAction::SaveOwnProfile {
            global_name,
            bio,
            pronouns,
        } => {
            if let Some(tok) = current_token.clone() {
                let px = proxy.clone();
                rt.spawn(async move {
                    let res = api::update_own_profile(&tok, &global_name, &bio, &pronouns).await;
                    let _ = px.send_event(AppEvent::OwnProfileSaved(res));
                });
            }
        }
        UiAction::OpenCallWindow {
            guild_id,
            channel_id,
            label,
        } => {
            let url = match guild_id {
                Some(gid) => format!("https://discord.com/channels/{gid}/{channel_id}"),
                None => format!("https://discord.com/channels/@me/{channel_id}"),
            };
            let pid = current_profile_id
                .clone()
                .unwrap_or_else(|| "default_call".to_string());
            *popup_webview = spawn_popup_webview(
                target,
                proxy.clone(),
                base_dir,
                &pid,
                &url,
                &format!("BuffCord Call - {label}"),
                current_token.as_deref(),
                PopupKind::Call,
            );
            if popup_webview.is_some() {
                ui.call_window_open = true;
                ui.call_label = label;
                ui.call_started_at = Some(Instant::now());
            } else {
                ui.notify_banner("Could not launch Call Window (WebView2 runtime required).");
            }
        }
        UiAction::CloseCallWindow => {
            *popup_webview = None;
            ui.call_window_open = false;
            ui.call_started_at = None;
            ui.call_label.clear();
            trim_process_tree_memory();
            ui.ram = measure_process_tree_memory();
            ui.notify_banner("Call ended. WebView2 RAM completely freed.");
        }
        UiAction::SetPresence(st) => {
            if let Some(gw) = gateway.as_ref() {
                gw.update_presence(st);
            }
        }
        UiAction::SaveConfig => {
            let _ = config.save_to(base_dir);
        }
        UiAction::StripNow => {
            if popup_webview.is_some() {
                ui.notify_banner(
                    "Call-Safe active: close Call Window first to strip to Game Mode.",
                );
            } else {
                main_window.set_visible(false);
                *stripped_game_mode = true;
                renderer.release_surface();
                images.trim_for_game_mode();
                trim_process_tree_memory();
                ui.ram = measure_process_tree_memory();
            }
        }
        UiAction::TestPing => {
            play_ping_sound();
            show_ping_toast(
                "BuffCord Test Ping",
                "Default Discord ping sound + Windows Toast notifications working!",
                base_dir,
            );
            flash_taskbar_window(main_hwnd);
        }
        UiAction::OpenUrl(url) => open_external_url(&url),
        UiAction::CopyText(txt) => {
            write_clipboard_text(&txt);
            ui.notify_banner("Copied to clipboard.");
        }
    }
}
