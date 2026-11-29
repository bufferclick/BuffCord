#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! BuffCord (`BC.exe`) — Ultra-fast, lightweight pure-Rust Discord client for Windows by Buffer.
//! Inspired by Vencord (https://github.com/Vendicated/Vencord).

mod accounts;
mod config;
mod crypto;
mod gateway;
mod icon;
mod ipc;
mod memory;
mod notify;
mod plugins;
mod ui;

use crate::accounts::{profile_webview_dir, AccountStore, AuthenticatedAccount};
use crate::config::{data_dir, BuffCordConfig};
use crate::gateway::{spawn_ping_daemon, GatewayHandle, PingNotification};
use crate::ipc::{IpcRequest, StateSnapshot};
use crate::plugins::BUILTIN_PLUGINS;
use base64::Engine;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
#[cfg(target_os = "windows")]
use tao::platform::windows::WindowExtWindows;
use tao::window::{Theme as WindowTheme, UserAttentionType, Window, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use wry::{
    NewWindowResponse, PermissionKind, PermissionResponse, WebContext, WebView, WebViewBuilder,
};
#[cfg(target_os = "windows")]
use wry::{MemoryUsageLevel, Theme as WebViewTheme, WebViewBuilderExtWindows, WebViewExtWindows};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const TITLE_ACTIVE: &str = "BuffCord";
const TITLE_HIBERNATED: &str = "BuffCord - Game Mode (Listening for Pings)";
const TITLE_CALL_SAFE: &str = "BuffCord - Call-Safe Mode";
const LAUNCHER_URL: &str = "buffcord://localhost/login";
const DISCORD_LOGIN_URL: &str = "https://discord.com/login";
const DEFAULT_DISCORD_URL: &str = "https://discord.com/channels/@me";

#[derive(Debug)]
enum AppEvent {
    Ipc(String),
    HibernateTimerFired(u64),
    PostSuspendTrim(u64),
    RamTick,
    GatewayPing(Box<PingNotification>),
    TrayIcon(Box<TrayIconEvent>),
    Menu(MenuEvent),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HibernationState {
    Active,
    /// Voice/video/screen-share call active: keeps WebRTC connected while collapsing chat paint.
    CallSafeStripped,
    /// Default instant-resume strip: WebView2 suspended via TrySuspend + hidden + low-memory +
    /// working set trimmed across entire process tree. Restores in ~0.01s via Resume()!
    InstantSuspended,
    /// Optional deep strip: WebView2 destroyed completely, leaving only pure-Rust Gateway daemon.
    FullDestroyed,
}

/// Holds the active WebView2 instance alongside its owning WebContext.
/// `webview` is declared before `_context` so Rust drops `webview` first cleanly.
struct ActiveWebView {
    webview: WebView,
    browser_pid: Option<u32>,
    _context: WebContext,
}

struct AppState {
    data_dir: PathBuf,
    config: BuffCordConfig,
    accounts: AccountStore,
    hibernation: HibernationState,
    hibernate_gen: u64,
    in_call: bool,
    dialog_guard: bool,
    unread_pings: u32,
    pending_ping_path: Option<String>,
    showing_launcher: bool,
    active_webview: Option<ActiveWebView>,
    gateway_handle: Option<GatewayHandle>,
    tray: Option<TrayIcon>,
}

impl AppState {
    fn browser_pid(&self) -> Option<u32> {
        self.active_webview.as_ref().and_then(|wv| wv.browser_pid)
    }

    fn snapshot(&self) -> StateSnapshot {
        StateSnapshot {
            version: APP_VERSION,
            active_profile_id: self.accounts.active_profile_id.clone(),
            accounts: self.accounts.public_list(),
            config: self.config.clone(),
            plugin_catalog: BUILTIN_PLUGINS,
            ram: memory::measure_memory(self.browser_pid()),
            in_call: self.in_call,
            auto_hibernate_active: self.config.should_auto_hibernate(),
            has_cached_discord_ping: notify::has_cached_discord_ping(),
        }
    }

    fn push_state_to_webview(&self) {
        if let Some(active) = &self.active_webview {
            if let Ok(json) = serde_json::to_string(&self.snapshot()) {
                let script = format!(
                    "if(window.__buffcordReceiveState){{window.__buffcordReceiveState({json});}}"
                );
                let _ = active.webview.evaluate_script(&script);
            }
        }
    }

    fn push_live_ram(&self) {
        if self.hibernation != HibernationState::Active {
            return;
        }
        if let Some(active) = &self.active_webview {
            let ram = memory::measure_memory(active.browser_pid);
            let script = format!(
                "if(window.__buffcordUpdateRam){{window.__buffcordUpdateRam({},{},{},{});}}",
                ram.total_mb, ram.host_mb, ram.webview_mb, ram.process_count
            );
            let _ = active.webview.evaluate_script(&script);
        }
    }

    fn update_tray_status(&self) {
        if let Some(tray) = &self.tray {
            let has_pings = self.unread_pings > 0;
            let _ = tray.set_icon(icon::tray_icon(has_pings));

            let ram_mb = memory::measure_memory(self.browser_pid()).total_mb;
            let tooltip = match (self.hibernation, self.unread_pings) {
                (HibernationState::InstantSuspended | HibernationState::FullDestroyed, 0) => {
                    format!("BuffCord - Game Mode ({ram_mb} MB, Listening for Pings)")
                }
                (HibernationState::InstantSuspended | HibernationState::FullDestroyed, n) => {
                    format!("BuffCord - {n} unread ping(s) [Game Mode, {ram_mb} MB]")
                }
                (HibernationState::CallSafeStripped, 0) => {
                    format!("BuffCord - Call-Safe Mode ({ram_mb} MB)")
                }
                (HibernationState::CallSafeStripped, n) => {
                    format!("BuffCord - {n} unread ping(s) [Call-Safe Mode]")
                }
                (HibernationState::Active, 0) => format!("BuffCord by Buffer ({ram_mb} MB)"),
                (HibernationState::Active, n) => {
                    format!("BuffCord by Buffer - {n} unread ping(s)")
                }
            };
            let _ = tray.set_tooltip(Some(tooltip));
        }
    }

    fn stop_gateway(&mut self) {
        if let Some(handle) = self.gateway_handle.take() {
            handle.stop();
        }
    }

    fn start_gateway_if_ready(
        &mut self,
        runtime: &tokio::runtime::Handle,
        proxy: &EventLoopProxy<AppEvent>,
    ) {
        self.stop_gateway();
        let Some(acc) = self.accounts.active_account() else {
            return;
        };
        let Some(token) = acc.decrypt_token() else {
            return;
        };
        let known_uid = acc.discord_user_id.clone();
        let alert_everyone = self.config.game_mode.alert_on_everyone;
        let proxy_clone = proxy.clone();
        self.gateway_handle = Some(spawn_ping_daemon(
            runtime,
            token,
            known_uid,
            alert_everyone,
            move |ping| {
                let _ = proxy_clone.send_event(AppEvent::GatewayPing(Box::new(ping)));
            },
        ));
    }

    fn save_current_url(&mut self) {
        if self.showing_launcher {
            return;
        }
        if let (Some(active), Some(profile_id)) = (
            &self.active_webview,
            self.accounts.active_profile_id.clone(),
        ) {
            if let Ok(url) = active.webview.url() {
                self.accounts.update_last_url(&profile_id, &url);
                let _ = self.accounts.save_to(&self.data_dir);
            }
        }
    }

    fn mount_webview(
        &mut self,
        window: &Window,
        proxy: &EventLoopProxy<AppEvent>,
        profile_dir: PathBuf,
        target_url: &str,
        is_launcher: bool,
    ) {
        self.active_webview = None;
        self.showing_launcher = is_launcher;

        if let Ok(wv) = build_webview(window, proxy.clone(), profile_dir, target_url) {
            self.active_webview = Some(wv);
            self.hibernation = HibernationState::Active;
            window.set_title(TITLE_ACTIVE);
            self.update_tray_status();
        }
    }

    fn mount_active_account_or_launcher(
        &mut self,
        window: &Window,
        proxy: &EventLoopProxy<AppEvent>,
    ) {
        if let Some(acc) = self.accounts.active_account().cloned() {
            let dir = profile_webview_dir(&self.data_dir, &acc.profile_id);
            let url = self
                .pending_ping_path
                .take()
                .map(|p| format!("https://discord.com{p}"))
                .unwrap_or_else(|| acc.last_url.clone());
            self.mount_webview(window, proxy, dir, &url, false);
        } else {
            let dir = self.data_dir.join("launcher_profile");
            self.mount_webview(window, proxy, dir, LAUNCHER_URL, true);
        }
    }

    /// Strips rendering & CPU/GPU when switching to a game or another app.
    /// - In active call: Call-Safe Strip Mode (WebRTC stays connected, low memory + chat hidden).
    /// - Instant Resume Mode (default): `SetIsVisible(false)` + `MemoryUsageLevel::Low` +
    ///   `ICoreWebView2_3::TrySuspend()` + full process-tree `K32EmptyWorkingSet` + pure-Rust
    ///   Gateway ping daemon. Restores in ~0.01s with ZERO page reload!
    /// - Deep Destroy Mode (optional): destroys WebView2 completely + pure-Rust Gateway daemon.
    fn enter_game_mode(
        &mut self,
        window: &Window,
        runtime: &tokio::runtime::Handle,
        proxy: &EventLoopProxy<AppEvent>,
    ) {
        if self.hibernation != HibernationState::Active {
            return;
        }
        if self.showing_launcher && self.accounts.public_list().is_empty() {
            return;
        }

        if self.in_call {
            self.hibernation = HibernationState::CallSafeStripped;
            let pid = self.browser_pid();
            if let Some(active) = &self.active_webview {
                let _ = active.webview.evaluate_script(
                    "if(window.__buffcordEnterCallSafeStrip){window.__buffcordEnterCallSafeStrip();}",
                );
                #[cfg(target_os = "windows")]
                {
                    let _ = active.webview.set_memory_usage_level(MemoryUsageLevel::Low);
                }
            }
            window.set_title(TITLE_CALL_SAFE);
            memory::trim_process_tree(pid);
            self.update_tray_status();
            return;
        }

        self.save_current_url();

        if self.config.game_mode.instant_resume {
            if let Some(active) = &self.active_webview {
                let pid = active.browser_pid;
                let _ = active.webview.evaluate_script(
                    "if(window.__buffcordPrepareSuspend){window.__buffcordPrepareSuspend();}",
                );
                let _ = active.webview.set_visible(false);
                #[cfg(target_os = "windows")]
                {
                    let _ = active.webview.set_memory_usage_level(MemoryUsageLevel::Low);
                    suspend_webview2(&active.webview, pid);
                }
                self.hibernation = HibernationState::InstantSuspended;
                self.start_gateway_if_ready(runtime, proxy);
                window.set_title(TITLE_HIBERNATED);
                memory::trim_process_tree(pid);
                schedule_post_suspend_trim(runtime, proxy, self.hibernate_gen);
                self.update_tray_status();
                return;
            }
        }

        // Deep Destroy fallback / optional setting
        self.active_webview = None;
        self.hibernation = HibernationState::FullDestroyed;
        self.start_gateway_if_ready(runtime, proxy);
        window.set_title(TITLE_HIBERNATED);
        memory::trim_process_tree(None);
        self.update_tray_status();
    }

    /// Restores BuffCord instantaneously (~0.01s in Instant Resume mode) on return.
    fn exit_game_mode(&mut self, window: &Window, proxy: &EventLoopProxy<AppEvent>) {
        self.hibernate_gen = self.hibernate_gen.wrapping_add(1);
        self.unread_pings = 0;

        match self.hibernation {
            HibernationState::Active => {
                self.update_tray_status();
            }
            HibernationState::CallSafeStripped => {
                self.hibernation = HibernationState::Active;
                if let Some(active) = &self.active_webview {
                    #[cfg(target_os = "windows")]
                    {
                        let _ = active
                            .webview
                            .set_memory_usage_level(MemoryUsageLevel::Normal);
                    }
                    let _ = active.webview.evaluate_script(
                        "if(window.__buffcordExitCallSafeStrip){window.__buffcordExitCallSafeStrip();}",
                    );
                }
                window.set_title(TITLE_ACTIVE);
                self.update_tray_status();
                self.push_live_ram();
            }
            HibernationState::InstantSuspended => {
                self.stop_gateway();
                self.hibernation = HibernationState::Active;
                let ping_path = self.pending_ping_path.take();
                if let Some(active) = &self.active_webview {
                    #[cfg(target_os = "windows")]
                    {
                        resume_webview2(&active.webview);
                        let _ = active
                            .webview
                            .set_memory_usage_level(MemoryUsageLevel::Normal);
                    }
                    let _ = active.webview.set_visible(true);
                    let _ = active.webview.focus();

                    let path_arg = ping_path
                        .and_then(|p| serde_json::to_string(&p).ok())
                        .unwrap_or_else(|| "null".to_string());
                    let script = format!(
                        "if(window.__buffcordOnResume){{window.__buffcordOnResume({path_arg});}}"
                    );
                    let _ = active.webview.evaluate_script(&script);
                } else {
                    self.mount_active_account_or_launcher(window, proxy);
                }
                window.set_title(TITLE_ACTIVE);
                self.update_tray_status();
                self.push_live_ram();
            }
            HibernationState::FullDestroyed => {
                self.stop_gateway();
                self.hibernation = HibernationState::Active;
                self.mount_active_account_or_launcher(window, proxy);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn get_webview_browser_pid(webview: &WebView) -> Option<u32> {
    let mut pid: u32 = 0;
    unsafe {
        if webview.webview().BrowserProcessId(&mut pid).is_ok() && pid != 0 {
            return Some(pid);
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn get_webview_browser_pid(_webview: &WebView) -> Option<u32> {
    None
}

#[cfg(target_os = "windows")]
fn suspend_webview2(webview: &WebView, browser_pid: Option<u32>) {
    use webview2_com::{Microsoft::Web::WebView2::Win32::ICoreWebView2_3, TrySuspendCompletedHandler};
    use windows_core::Interface;

    if let Ok(wv3) = webview.webview().cast::<ICoreWebView2_3>() {
        let handler = TrySuspendCompletedHandler::create(Box::new(move |_hr, _ok| {
            memory::trim_process_tree(browser_pid);
            Ok(())
        }));
        unsafe {
            let _ = wv3.TrySuspend(&handler);
        }
    }
}

#[cfg(target_os = "windows")]
fn resume_webview2(webview: &WebView) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use windows_core::Interface;

    if let Ok(wv3) = webview.webview().cast::<ICoreWebView2_3>() {
        unsafe {
            let _ = wv3.Resume();
        }
    }
}

fn build_webview(
    window: &Window,
    proxy: EventLoopProxy<AppEvent>,
    profile_dir: PathBuf,
    target_url: &str,
) -> wry::Result<ActiveWebView> {
    let _ = std::fs::create_dir_all(&profile_dir);
    let mut web_context = WebContext::new(Some(profile_dir));

    let webview = {
        let builder = WebViewBuilder::new_with_web_context(&mut web_context)
            .with_background_color((30, 31, 34, 255))
            .with_autoplay(true)
            .with_clipboard(true)
            .with_custom_protocol("buffcord".into(), |_id, req| {
                ui::handle_custom_protocol(req)
            })
            .with_initialization_script(ui::INJECT_JS)
            .with_permission_handler(|kind| match kind {
                PermissionKind::Microphone
                | PermissionKind::Camera
                | PermissionKind::DisplayCapture
                | PermissionKind::Notifications
                | PermissionKind::ClipboardRead
                | PermissionKind::Autoplay
                | PermissionKind::WindowManagement
                | PermissionKind::LocalFonts
                | PermissionKind::Other => PermissionResponse::Allow,
                _ => PermissionResponse::Default,
            })
            .with_new_window_req_handler(|url, _features| {
                if url.starts_with("https://discord.com/")
                    || url.starts_with("https://ptb.discord.com/")
                    || url.starts_with("https://canary.discord.com/")
                {
                    NewWindowResponse::Allow
                } else {
                    memory::open_external_url(&url);
                    NewWindowResponse::Deny
                }
            })
            .with_ipc_handler(move |req| {
                let _ = proxy.send_event(AppEvent::Ipc(req.body().clone()));
            })
            .with_url(target_url);

        #[cfg(target_os = "windows")]
        let builder = builder
            .with_theme(WebViewTheme::Dark)
            .with_additional_browser_args(
                "--enable-gpu-rasterization \
                 --enable-zero-copy \
                 --enable-features=CanvasOopRasterization,BackForwardCache \
                 --disable-background-networking \
                 --disable-component-update \
                 --disable-domain-reliability \
                 --disable-sync \
                 --no-first-run \
                 --disable-breakpad \
                 --disable-crash-reporter \
                 --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion,Translate,OptimizationHints,MediaRouter \
                 --autoplay-policy=no-user-gesture-required \
                 --disable-background-media-suspend \
                 --enable-webrtc-hide-local-ips-with-mdns \
                 --disk-cache-size=104857600",
            );

        builder.build(window)?
    };

    let browser_pid = get_webview_browser_pid(&webview);

    Ok(ActiveWebView {
        webview,
        browser_pid,
        _context: web_context,
    })
}

fn schedule_hibernate_timer(
    runtime: &tokio::runtime::Handle,
    proxy: &EventLoopProxy<AppEvent>,
    delay_ms: u64,
    generation: u64,
) {
    let proxy_clone = proxy.clone();
    runtime.spawn(async move {
        if delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
        let _ = proxy_clone.send_event(AppEvent::HibernateTimerFired(generation));
    });
}

fn schedule_post_suspend_trim(
    runtime: &tokio::runtime::Handle,
    proxy: &EventLoopProxy<AppEvent>,
    generation: u64,
) {
    let proxy_clone = proxy.clone();
    runtime.spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let _ = proxy_clone.send_event(AppEvent::PostSuspendTrim(generation));
    });
}

fn restore_window(window: &Window, main_hwnd: isize) {
    window.set_visible(true);
    window.set_minimized(false);
    window.set_focus();
    memory::bring_hwnd_to_front(main_hwnd);
}

fn handle_ipc(
    raw: &str,
    state: &mut AppState,
    window: &Window,
    runtime: &tokio::runtime::Handle,
    proxy: &EventLoopProxy<AppEvent>,
) {
    let Ok(req) = serde_json::from_str::<IpcRequest>(raw) else {
        return;
    };

    match req {
        IpcRequest::GetState => {
            state.push_state_to_webview();
        }
        IpcRequest::AddAccount => {
            state.save_current_url();
            let pending = state.accounts.create_pending_profile();
            let _ = state.accounts.save_to(&state.data_dir);
            let dir = profile_webview_dir(&state.data_dir, &pending.profile_id);
            state.mount_webview(window, proxy, dir, DISCORD_LOGIN_URL, false);
        }
        IpcRequest::SwitchAccount { profile_id } => {
            state.save_current_url();
            let base = state.data_dir.clone();
            state.accounts.prune_unauthenticated(&base, Some(&profile_id));
            if let Some(target) = state.accounts.switch_to(&profile_id).cloned() {
                let _ = state.accounts.save_to(&state.data_dir);
                let dir = profile_webview_dir(&state.data_dir, &target.profile_id);
                state.mount_webview(window, proxy, dir, &target.last_url, false);
            }
        }
        IpcRequest::RemoveAccount { profile_id } => {
            let base = state.data_dir.clone();
            let was_active = state.accounts.active_profile_id.as_deref() == Some(&profile_id);
            if state.accounts.remove_account(&base, &profile_id) {
                let _ = state.accounts.save_to(&state.data_dir);
                if was_active {
                    state.mount_active_account_or_launcher(window, proxy);
                } else {
                    state.push_state_to_webview();
                }
            }
        }
        IpcRequest::OpenLauncher => {
            state.save_current_url();
            let dir = state.data_dir.join("launcher_profile");
            state.mount_webview(window, proxy, dir, LAUNCHER_URL, true);
        }
        IpcRequest::AccountDetected {
            user_id,
            username,
            global_name,
            avatar,
            token,
        } => {
            let active_id = state
                .accounts
                .active_profile_id
                .clone()
                .unwrap_or_else(|| state.accounts.create_pending_profile().profile_id);
            if state.accounts.record_authenticated_account(
                &active_id,
                AuthenticatedAccount {
                    discord_user_id: user_id,
                    username,
                    global_name,
                    avatar_hash: avatar,
                    token,
                },
            ) {
                let _ = state.accounts.save_to(&state.data_dir);
            }
            state.push_state_to_webview();
        }
        IpcRequest::TokenCaptured { token } => {
            if let Some(active_id) = state.accounts.active_profile_id.clone() {
                if state.accounts.update_token(&active_id, &token) {
                    let _ = state.accounts.save_to(&state.data_dir);
                    state.push_state_to_webview();
                }
            }
        }
        IpcRequest::CachePingSound { wav_base64 } => {
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(wav_base64.trim()) {
                if notify::save_and_load_discord_ping_wav(&state.data_dir, &bytes) {
                    state.push_state_to_webview();
                }
            }
        }
        IpcRequest::TogglePlugin { plugin_id, enabled } => {
            state.config.plugins.insert(plugin_id, enabled);
            let _ = state.config.save_to(&state.data_dir);
            state.push_state_to_webview();
        }
        IpcRequest::UpdateGameMode {
            auto_hibernate,
            instant_resume,
            hibernate_delay_ms,
            close_to_tray,
            play_ping_sound,
            show_toast_notifications,
            alert_on_everyone,
            flash_taskbar_on_ping,
        } => {
            state.config.game_mode.auto_hibernate = auto_hibernate;
            state.config.game_mode.instant_resume = instant_resume;
            state.config.game_mode.hibernate_delay_ms = hibernate_delay_ms.min(30_000);
            state.config.game_mode.close_to_tray = close_to_tray;
            state.config.game_mode.play_ping_sound = play_ping_sound;
            state.config.game_mode.show_toast_notifications = show_toast_notifications;
            state.config.game_mode.alert_on_everyone = alert_on_everyone;
            state.config.game_mode.flash_taskbar_on_ping = flash_taskbar_on_ping;
            let _ = state.config.save_to(&state.data_dir);
            state.push_state_to_webview();
        }
        IpcRequest::SaveQuickCss { css } => {
            state.config.quick_css = css;
            let _ = state.config.save_to(&state.data_dir);
            state.push_state_to_webview();
        }
        IpcRequest::CallStateChanged { in_call } => {
            state.in_call = in_call;
        }
        IpcRequest::DialogGuard { active } => {
            state.dialog_guard = active;
        }
        IpcRequest::TriggerHibernateNow => {
            state.hibernate_gen = state.hibernate_gen.wrapping_add(1);
            window.set_minimized(true);
            state.enter_game_mode(window, runtime, proxy);
        }
        IpcRequest::TestPingNotification => {
            trigger_ping_feedback(
                "BuffCord Test Ping",
                "Default Discord ping sound and Game Mode notifications are ready.",
                &state.config,
                &state.data_dir,
                window,
            );
        }
        IpcRequest::OpenExternal { url } => {
            memory::open_external_url(&url);
        }
    }
}

fn trigger_ping_feedback(
    title: &str,
    body: &str,
    config: &BuffCordConfig,
    data_dir: &Path,
    window: &Window,
) {
    if config.game_mode.play_ping_sound {
        notify::play_ping_sound();
    }
    if config.game_mode.show_toast_notifications {
        notify::show_ping_toast(title, body, data_dir);
    }
    if config.game_mode.flash_taskbar_on_ping {
        window.request_user_attention(Some(UserAttentionType::Informational));
    }
}

fn main() {
    let Some(_single_instance) = memory::acquire_single_instance() else {
        return;
    };

    let root_dir = data_dir();
    let _ = std::fs::create_dir_all(&root_dir);
    notify::register_windows_toast_aumid(&root_dir);
    notify::init_cached_ping_sound(&root_dir);

    let config = BuffCordConfig::load_from(&root_dir);
    let mut accounts = AccountStore::load_from(&root_dir);
    accounts.prune_unauthenticated(&root_dir, None);
    let _ = accounts.save_to(&root_dir);

    // Lightweight 2-worker Tokio runtime for Gateway ping daemon, debounce timers & live RAM ticker
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("Failed to initialize BuffCord async runtime");
    let rt_handle = runtime.handle().clone();

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    // Live 2-second RAM sampler (only evaluates while window is active; zero work while gaming)
    {
        let ram_proxy = proxy.clone();
        rt_handle.spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(2));
            loop {
                ticker.tick().await;
                if ram_proxy.send_event(AppEvent::RamTick).is_err() {
                    break;
                }
            }
        });
    }

    let tray_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = tray_proxy.send_event(AppEvent::TrayIcon(Box::new(event)));
    }));

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event| {
        let _ = menu_proxy.send_event(AppEvent::Menu(event));
    })));

    let tray_menu = Menu::new();
    let item_show = MenuItem::new("Show / Restore BuffCord", true, None);
    let item_strip = MenuItem::new("Strip to Game Mode Now", true, None);
    let item_launcher = MenuItem::new("Accounts & Login", true, None);
    let item_test_ping = MenuItem::new("Test Ping Sound", true, None);
    let item_quit = MenuItem::new("Quit BuffCord", true, None);

    let _ = tray_menu.append_items(&[
        &item_show,
        &item_strip,
        &item_launcher,
        &item_test_ping,
        &PredefinedMenuItem::separator(),
        &item_quit,
    ]);

    let window = WindowBuilder::new()
        .with_title(TITLE_ACTIVE)
        .with_inner_size(LogicalSize::new(
            f64::from(config.window_width),
            f64::from(config.window_height),
        ))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0))
        .with_theme(Some(WindowTheme::Dark))
        .with_window_icon(icon::window_icon())
        .build(&event_loop)
        .expect("Failed to create BuffCord window");

    #[cfg(target_os = "windows")]
    let main_hwnd: isize = window.hwnd();
    #[cfg(not(target_os = "windows"))]
    let main_hwnd: isize = 0;

    let mut state = AppState {
        data_dir: root_dir,
        config,
        accounts,
        hibernation: HibernationState::Active,
        hibernate_gen: 0,
        in_call: false,
        dialog_guard: false,
        unread_pings: 0,
        pending_ping_path: None,
        showing_launcher: false,
        active_webview: None,
        gateway_handle: None,
        tray: None,
    };

    if let Some(acc) = state.accounts.active_account().cloned() {
        let url = if acc.last_url.starts_with("https://discord.com/") {
            acc.last_url
        } else {
            DEFAULT_DISCORD_URL.to_string()
        };
        let dir = profile_webview_dir(&state.data_dir, &acc.profile_id);
        state.mount_webview(&window, &proxy, dir, &url, false);
    } else {
        let dir = state.data_dir.join("launcher_profile");
        state.mount_webview(&window, &proxy, dir, LAUNCHER_URL, true);
    }

    let id_show = item_show.id().clone();
    let id_strip = item_strip.id().clone();
    let id_launcher = item_launcher.id().clone();
    let id_test_ping = item_test_ping.id().clone();
    let id_quit = item_quit.id().clone();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::NewEvents(StartCause::Init) => {
                if let Some(t_icon) = icon::tray_icon(false) {
                    if let Ok(tray) = TrayIconBuilder::new()
                        .with_menu(Box::new(tray_menu.clone()))
                        .with_tooltip("BuffCord by Buffer")
                        .with_icon(t_icon)
                        .build()
                    {
                        state.tray = Some(tray);
                        state.update_tray_status();
                    }
                }
            }

            Event::WindowEvent { event, .. } => match event {
                WindowEvent::Focused(true) => {
                    state.exit_game_mode(&window, &proxy);
                }

                WindowEvent::Focused(false) => {
                    if state.config.should_auto_hibernate()
                        && state.hibernation == HibernationState::Active
                        && !state.dialog_guard
                    {
                        state.hibernate_gen = state.hibernate_gen.wrapping_add(1);
                        let generation = state.hibernate_gen;
                        let delay = state.config.game_mode.hibernate_delay_ms;
                        schedule_hibernate_timer(&rt_handle, &proxy, delay, generation);
                    }
                }

                WindowEvent::Resized(size) => {
                    if size.width == 0 && size.height == 0 {
                        if state.config.should_auto_hibernate() {
                            state.hibernate_gen = state.hibernate_gen.wrapping_add(1);
                            state.enter_game_mode(&window, &rt_handle, &proxy);
                        }
                    } else if size.width >= 720 && size.height >= 480 {
                        let scale = window.scale_factor();
                        state.config.window_width = (f64::from(size.width) / scale) as u32;
                        state.config.window_height = (f64::from(size.height) / scale) as u32;
                    }
                }

                WindowEvent::CloseRequested => {
                    let _ = state.config.save_to(&state.data_dir);
                    if state.config.game_mode.close_to_tray {
                        state.hibernate_gen = state.hibernate_gen.wrapping_add(1);
                        window.set_visible(false);
                        state.enter_game_mode(&window, &rt_handle, &proxy);
                    } else {
                        state.save_current_url();
                        state.stop_gateway();
                        state.active_webview = None;
                        state.tray = None;
                        *control_flow = ControlFlow::Exit;
                    }
                }

                _ => {}
            },

            Event::UserEvent(AppEvent::RamTick) => {
                if state.hibernation == HibernationState::Active
                    && window.is_visible()
                    && !window.is_minimized()
                {
                    state.push_live_ram();
                }
            }

            Event::UserEvent(AppEvent::HibernateTimerFired(generation)) => {
                if generation != state.hibernate_gen {
                    return;
                }
                if state.dialog_guard || !state.config.should_auto_hibernate() {
                    return;
                }
                if memory::is_foreground_owned_by_buffcord(main_hwnd, state.browser_pid())
                    && !window.is_minimized()
                {
                    return;
                }
                state.enter_game_mode(&window, &rt_handle, &proxy);
            }

            Event::UserEvent(AppEvent::PostSuspendTrim(generation)) => {
                if generation == state.hibernate_gen
                    && state.hibernation == HibernationState::InstantSuspended
                {
                    memory::trim_process_tree(state.browser_pid());
                    state.update_tray_status();
                }
            }

            Event::UserEvent(AppEvent::GatewayPing(ping)) => {
                state.unread_pings = state.unread_pings.saturating_add(1);
                if !ping.channel_id.is_empty() {
                    let path = match &ping.guild_id {
                        Some(gid) => format!("/channels/{gid}/{}", ping.channel_id),
                        None => format!("/channels/@me/{}", ping.channel_id),
                    };
                    state.pending_ping_path = Some(path);
                }

                let title = format!("{} ({})", ping.author, ping.context_label);
                trigger_ping_feedback(&title, &ping.preview, &state.config, &state.data_dir, &window);
                state.update_tray_status();
            }

            Event::UserEvent(AppEvent::Ipc(raw)) => {
                handle_ipc(&raw, &mut state, &window, &rt_handle, &proxy);
            }

            Event::UserEvent(AppEvent::TrayIcon(tray_ev)) => {
                let should_restore = matches!(
                    *tray_ev,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } | TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    }
                );
                if should_restore {
                    restore_window(&window, main_hwnd);
                    state.exit_game_mode(&window, &proxy);
                }
            }

            Event::UserEvent(AppEvent::Menu(menu_ev)) => {
                if menu_ev.id == id_show {
                    restore_window(&window, main_hwnd);
                    state.exit_game_mode(&window, &proxy);
                } else if menu_ev.id == id_strip {
                    state.hibernate_gen = state.hibernate_gen.wrapping_add(1);
                    window.set_minimized(true);
                    state.enter_game_mode(&window, &rt_handle, &proxy);
                } else if menu_ev.id == id_launcher {
                    restore_window(&window, main_hwnd);
                    state.stop_gateway();
                    state.hibernation = HibernationState::Active;
                    let dir = state.data_dir.join("launcher_profile");
                    state.mount_webview(&window, &proxy, dir, LAUNCHER_URL, true);
                } else if menu_ev.id == id_test_ping {
                    trigger_ping_feedback(
                        "BuffCord Test Ping",
                        "Default Discord ping sound and Windows Toast are working.",
                        &state.config,
                        &state.data_dir,
                        &window,
                    );
                } else if menu_ev.id == id_quit {
                    let _ = state.config.save_to(&state.data_dir);
                    state.save_current_url();
                    state.stop_gateway();
                    state.active_webview = None;
                    state.tray = None;
                    *control_flow = ControlFlow::Exit;
                }
            }

            _ => {}
        }
    });
}
