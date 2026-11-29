//! Pure-Rust Android JNI engine (`libbuffcord.so`) powering `BC.apk`.
//!
//! Shares the exact same Rust core as Windows `BC.exe`:
//! - Multi-account vault (`accounts.rs`)
//! - Persistent config & 13 Vencord-inspired plugins (`config.rs`, `plugins.rs`)
//! - Pure-Rust async Discord Gateway v10 Ping Daemon over `rustls` (`gateway.rs`)
//! - Official Discord `message1` ping WAV cache + marimba fallback (`notify.rs`)
//! - Direct Linux kernel `/proc/self/status` RAM telemetry (`memory.rs`)
//! - Embedded `welcome.html` and `inject.js` (`ui/mod.rs`)

use crate::accounts::{AccountStore, AuthenticatedAccount};
use crate::config::BuffCordConfig;
use crate::gateway::{spawn_ping_daemon, GatewayHandle};
use crate::ipc::{IpcRequest, StateSnapshot};
use crate::memory;
use crate::notify;
use crate::plugins::BUILTIN_PLUGINS;
use crate::ui;
use base64::Engine;
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::jstring;
use jni::{JNIEnv, JavaVM};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const DISCORD_LOGIN_URL: &str = "https://discord.com/login";
const DEFAULT_DISCORD_URL: &str = "https://discord.com/channels/@me";

struct AndroidState {
    data_dir: PathBuf,
    config: BuffCordConfig,
    accounts: AccountStore,
    in_call: bool,
    dialog_guard: bool,
    pending_ping_path: Option<String>,
    gateway_handle: Option<GatewayHandle>,
}

impl AndroidState {
    fn snapshot(&self) -> StateSnapshot {
        StateSnapshot {
            version: APP_VERSION,
            active_profile_id: self.accounts.active_profile_id.clone(),
            accounts: self.accounts.public_list(),
            config: self.config.clone(),
            plugin_catalog: BUILTIN_PLUGINS,
            ram: memory::measure_memory(None),
            in_call: self.in_call,
            auto_hibernate_active: self.config.should_auto_hibernate(),
            has_cached_discord_ping: notify::has_cached_discord_ping(),
        }
    }

    fn stop_gateway(&mut self) {
        if let Some(handle) = self.gateway_handle.take() {
            handle.stop();
        }
    }
}

struct AndroidEngine {
    runtime: tokio::runtime::Runtime,
    vm: JavaVM,
    callback: Mutex<Option<GlobalRef>>,
    state: Mutex<AndroidState>,
}

static ENGINE: OnceLock<AndroidEngine> = OnceLock::new();

fn to_jstring(env: &mut JNIEnv, text: &str) -> jstring {
    match env.new_string(text) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn from_jstring(env: &mut JNIEnv, input: &JString) -> String {
    env.get_string(input)
        .map(String::from)
        .unwrap_or_default()
}

fn invoke_java_ping(
    title: &str,
    preview: &str,
    ping_path: &str,
    play_sound: bool,
    show_toast: bool,
    wav_path: &str,
) {
    let Some(engine) = ENGINE.get() else {
        return;
    };
    let cb_clone = {
        let Ok(guard) = engine.callback.lock() else {
            return;
        };
        guard.as_ref().cloned()
    };
    let Some(cb) = cb_clone else {
        return;
    };

    let Ok(mut env) = engine.vm.attach_current_thread() else {
        return;
    };
    let Ok(j_title) = env.new_string(title) else {
        return;
    };
    let Ok(j_preview) = env.new_string(preview) else {
        return;
    };
    let Ok(j_path) = env.new_string(ping_path) else {
        return;
    };
    let Ok(j_wav) = env.new_string(wav_path) else {
        return;
    };

    let _ = env.call_method(
        &cb,
        "onGatewayPing",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;ZZLjava/lang/String;)V",
        &[
            JValue::Object(&j_title),
            JValue::Object(&j_preview),
            JValue::Object(&j_path),
            JValue::Bool(u8::from(play_sound)),
            JValue::Bool(u8::from(show_toast)),
            JValue::Object(&j_wav),
        ],
    );
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeInit(
    mut env: JNIEnv,
    _class: JClass,
    data_dir_jstr: JString,
    callback_obj: JObject,
) {
    // Ensure rustls has its ring crypto provider installed for Discord Gateway WSS
    let _ = rustls::crypto::ring::default_provider().install_default();

    let dir_str = from_jstring(&mut env, &data_dir_jstr);
    let root_dir = PathBuf::from(dir_str).join("BuffCord");
    let _ = std::fs::create_dir_all(&root_dir);
    notify::init_cached_ping_sound(&root_dir);
    let _ = notify::ensure_ping_wav_file(&root_dir);

    let global_cb = env.new_global_ref(callback_obj).ok();

    if let Some(existing) = ENGINE.get() {
        if let Ok(mut cb_guard) = existing.callback.lock() {
            *cb_guard = global_cb;
        }
        return;
    }

    let Ok(vm) = env.get_java_vm() else {
        return;
    };

    let config = BuffCordConfig::load_from(&root_dir);
    let mut accounts = AccountStore::load_from(&root_dir);
    accounts.prune_unauthenticated(&root_dir, None);
    let _ = accounts.save_to(&root_dir);

    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
        return;
    };

    let engine = AndroidEngine {
        runtime,
        vm,
        callback: Mutex::new(global_cb),
        state: Mutex::new(AndroidState {
            data_dir: root_dir,
            config,
            accounts,
            in_call: false,
            dialog_guard: false,
            pending_ping_path: None,
            gateway_handle: None,
        }),
    };

    let _ = ENGINE.set(engine);
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeGetWelcomeHtml(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    to_jstring(&mut env, ui::WELCOME_HTML)
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeGetInjectJs(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    to_jstring(&mut env, ui::INJECT_JS)
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeGetInitialLaunchJson(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let payload = if let Some(engine) = ENGINE.get() {
        if let Ok(mut state) = engine.state.lock() {
            let pending = state.pending_ping_path.take();
            if let Some(acc) = state.accounts.active_account().cloned() {
                let url = pending
                    .map(|p| format!("https://discord.com{p}"))
                    .unwrap_or_else(|| {
                        if acc.last_url.starts_with("https://discord.com/") {
                            acc.last_url.clone()
                        } else {
                            DEFAULT_DISCORD_URL.to_string()
                        }
                    });
                let token = acc.decrypt_token();
                json!({
                    "mode": "discord",
                    "url": url,
                    "token": token,
                })
            } else {
                json!({ "mode": "launcher" })
            }
        } else {
            json!({ "mode": "launcher" })
        }
    } else {
        json!({ "mode": "launcher" })
    };

    let s = serde_json::to_string(&payload).unwrap_or_else(|_| r#"{"mode":"launcher"}"#.to_string());
    to_jstring(&mut env, &s)
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeGetStateJson(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let s = ENGINE
        .get()
        .and_then(|e| e.state.lock().ok())
        .and_then(|st| serde_json::to_string(&st.snapshot()).ok())
        .unwrap_or_else(|| "{}".to_string());
    to_jstring(&mut env, &s)
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeGetRamJson(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let stats = memory::measure_memory(None);
    let s = serde_json::to_string(&stats)
        .unwrap_or_else(|_| r#"{"total_mb":0,"host_mb":0,"webview_mb":0,"process_count":1}"#.to_string());
    to_jstring(&mut env, &s)
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeGetPingWavPath(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let path_str = ENGINE
        .get()
        .and_then(|e| e.state.lock().ok())
        .map(|s| notify::ensure_ping_wav_file(&s.data_dir))
        .and_then(|p| p.to_str().map(str::to_string))
        .unwrap_or_default();
    to_jstring(&mut env, &path_str)
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeHandleIpc(
    mut env: JNIEnv,
    _class: JClass,
    raw_jstr: JString,
) -> jstring {
    let raw = from_jstring(&mut env, &raw_jstr);
    let response = process_ipc(&raw);
    let json_str = serde_json::to_string(&response).unwrap_or_else(|_| r#"{"kind":"noop"}"#.to_string());
    to_jstring(&mut env, &json_str)
}

fn process_ipc(raw: &str) -> Value {
    let Some(engine) = ENGINE.get() else {
        return json!({ "kind": "noop" });
    };
    let Ok(req) = serde_json::from_str::<IpcRequest>(raw) else {
        return json!({ "kind": "noop" });
    };
    let Ok(mut state) = engine.state.lock() else {
        return json!({ "kind": "noop" });
    };

    match req {
        IpcRequest::GetState => json!({
            "kind": "push_state",
            "state": state.snapshot(),
        }),
        IpcRequest::AddAccount => {
            let _pending = state.accounts.create_pending_profile();
            let _ = state.accounts.save_to(&state.data_dir);
            json!({
                "kind": "load_discord",
                "url": DISCORD_LOGIN_URL,
                "token": Value::Null,
                "clear_session": true,
                "state": state.snapshot(),
            })
        }
        IpcRequest::SwitchAccount { profile_id } => {
            let base = state.data_dir.clone();
            state.accounts.prune_unauthenticated(&base, Some(&profile_id));
            if let Some(target) = state.accounts.switch_to(&profile_id).cloned() {
                let _ = state.accounts.save_to(&state.data_dir);
                let token = target.decrypt_token();
                let url = if target.last_url.starts_with("https://discord.com/") {
                    target.last_url.clone()
                } else {
                    DEFAULT_DISCORD_URL.to_string()
                };
                json!({
                    "kind": "load_discord",
                    "url": url,
                    "token": token,
                    "clear_session": true,
                    "state": state.snapshot(),
                })
            } else {
                json!({ "kind": "noop" })
            }
        }
        IpcRequest::RemoveAccount { profile_id } => {
            let base = state.data_dir.clone();
            let was_active = state.accounts.active_profile_id.as_deref() == Some(&profile_id);
            if state.accounts.remove_account(&base, &profile_id) {
                let _ = state.accounts.save_to(&state.data_dir);
                if was_active {
                    if let Some(next) = state.accounts.active_account().cloned() {
                        let token = next.decrypt_token();
                        json!({
                            "kind": "load_discord",
                            "url": next.last_url,
                            "token": token,
                            "clear_session": true,
                            "state": state.snapshot(),
                        })
                    } else {
                        json!({
                            "kind": "load_launcher",
                            "clear_session": true,
                            "state": state.snapshot(),
                        })
                    }
                } else {
                    json!({
                        "kind": "push_state",
                        "state": state.snapshot(),
                    })
                }
            } else {
                json!({ "kind": "noop" })
            }
        }
        IpcRequest::OpenLauncher => json!({
            "kind": "load_launcher",
            "clear_session": false,
            "state": state.snapshot(),
        }),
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
            json!({
                "kind": "push_state",
                "state": state.snapshot(),
            })
        }
        IpcRequest::TokenCaptured { token } => {
            if let Some(active_id) = state.accounts.active_profile_id.clone() {
                if state.accounts.update_token(&active_id, &token) {
                    let _ = state.accounts.save_to(&state.data_dir);
                    return json!({
                        "kind": "push_state",
                        "state": state.snapshot(),
                    });
                }
            }
            json!({ "kind": "noop" })
        }
        IpcRequest::CachePingSound { wav_base64 } => {
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(wav_base64.trim()) {
                if notify::save_and_load_discord_ping_wav(&state.data_dir, &bytes) {
                    return json!({
                        "kind": "push_state",
                        "state": state.snapshot(),
                    });
                }
            }
            json!({ "kind": "noop" })
        }
        IpcRequest::TogglePlugin { plugin_id, enabled } => {
            state.config.plugins.insert(plugin_id, enabled);
            let _ = state.config.save_to(&state.data_dir);
            json!({
                "kind": "push_state",
                "state": state.snapshot(),
            })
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
            json!({
                "kind": "push_state",
                "state": state.snapshot(),
            })
        }
        IpcRequest::SaveQuickCss { css } => {
            state.config.quick_css = css;
            let _ = state.config.save_to(&state.data_dir);
            json!({
                "kind": "push_state",
                "state": state.snapshot(),
            })
        }
        IpcRequest::CallStateChanged { in_call } => {
            state.in_call = in_call;
            json!({ "kind": "noop" })
        }
        IpcRequest::DialogGuard { active } => {
            state.dialog_guard = active;
            json!({ "kind": "noop" })
        }
        IpcRequest::TriggerHibernateNow => json!({ "kind": "strip_now" }),
        IpcRequest::TestPingNotification => {
            let wav_path = notify::ensure_ping_wav_file(&state.data_dir);
            json!({
                "kind": "test_ping",
                "wav_path": wav_path.to_str().unwrap_or_default(),
                "play_sound": state.config.game_mode.play_ping_sound,
                "show_toast": state.config.game_mode.show_toast_notifications,
            })
        }
        IpcRequest::OpenExternal { url } => json!({
            "kind": "open_external",
            "url": url,
        }),
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeEnterBackground(
    mut env: JNIEnv,
    _class: JClass,
    current_url_jstr: JString,
) -> jstring {
    let current_url = from_jstring(&mut env, &current_url_jstr);
    let mode = enter_background_inner(&current_url);
    to_jstring(&mut env, mode)
}

fn enter_background_inner(current_url: &str) -> &'static str {
    let Some(engine) = ENGINE.get() else {
        return "none";
    };
    let Ok(mut state) = engine.state.lock() else {
        return "none";
    };

    if let Some(pid) = state.accounts.active_profile_id.clone() {
        if current_url.starts_with("https://discord.com/") {
            state.accounts.update_last_url(&pid, current_url);
            let _ = state.accounts.save_to(&state.data_dir);
        }
    }

    if state.dialog_guard {
        return "none";
    }
    if state.in_call {
        return "call_safe";
    }
    if !state.config.should_auto_hibernate() {
        return "none";
    }

    state.stop_gateway();

    let Some(acc) = state.accounts.active_account().cloned() else {
        return "none";
    };
    let Some(token) = acc.decrypt_token() else {
        return "strip";
    };

    let known_uid = acc.discord_user_id.clone();
    let alert_everyone = state.config.game_mode.alert_on_everyone;
    let play_sound = state.config.game_mode.play_ping_sound;
    let show_toast = state.config.game_mode.show_toast_notifications;
    let data_dir_clone = state.data_dir.clone();

    state.gateway_handle = Some(spawn_ping_daemon(
        engine.runtime.handle(),
        token,
        known_uid,
        alert_everyone,
        move |ping| {
            let path = if !ping.channel_id.is_empty() {
                match &ping.guild_id {
                    Some(gid) => format!("/channels/{gid}/{}", ping.channel_id),
                    None => format!("/channels/@me/{}", ping.channel_id),
                }
            } else {
                String::new()
            };

            if !path.is_empty() {
                if let Some(eng) = ENGINE.get() {
                    if let Ok(mut st) = eng.state.lock() {
                        st.pending_ping_path = Some(path.clone());
                    }
                }
            }

            let wav = notify::ensure_ping_wav_file(&data_dir_clone);
            let wav_str = wav.to_str().unwrap_or_default();
            let title = format!("{} ({})", ping.author, ping.context_label);
            invoke_java_ping(&title, &ping.preview, &path, play_sound, show_toast, wav_str);
        },
    ));

    "strip"
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeEnterForeground(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let pending = if let Some(engine) = ENGINE.get() {
        if let Ok(mut state) = engine.state.lock() {
            state.stop_gateway();
            state.pending_ping_path.take().unwrap_or_default()
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    to_jstring(&mut env, &pending)
}

#[no_mangle]
pub extern "system" fn Java_dev_buffer_buffcord_NativeBridge_nativeShutdown(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(engine) = ENGINE.get() {
        if let Ok(mut state) = engine.state.lock() {
            state.stop_gateway();
            let _ = state.config.save_to(&state.data_dir);
            let _ = state.accounts.save_to(&state.data_dir);
        }
    }
}
