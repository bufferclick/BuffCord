//! Pure-Rust Discord Gateway v10 WebSocket engine (`zlib-stream` compressed via `flate2`).
//!
//! Runs as a single ultra-lightweight async task (~2–4 MB RAM) that stays alive both while
//! BuffCord is active AND when stripped in Game Mode — meaning messages arriving while you
//! game are already in memory when you tab back in (0ms restore, zero reconnect!).

use crate::discord::api::{
    parse_channel, parse_components, parse_guild, parse_message, parse_user,
};
use crate::discord::{
    parse_user_settings_proto_guild_folders, safe_prefix, DiscordChannel, DiscordEmbed,
    DiscordGuild, DiscordMessage, DiscordUser, GuildFolder, MemberListRow, MessageComponent,
    PresenceStatus, Relationship, UserPresence,
};
use flate2::{Decompress, FlushDecompress};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{connect_async, tungstenite::Message};

const DISCORD_GATEWAY_URL: &str =
    "wss://gateway.discord.gg/?v=9&encoding=json&compress=zlib-stream";
const ZLIB_SUFFIX: [u8; 4] = [0x00, 0x00, 0xFF, 0xFF];
const WS_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct PingNotification {
    pub author: String,
    pub context_label: String,
    pub preview: String,
    pub channel_id: String,
    pub guild_id: Option<String>,
}

#[derive(Debug)]
pub struct ReadyData {
    pub self_user: DiscordUser,
    pub guilds: Vec<DiscordGuild>,
    pub guild_folders: Vec<GuildFolder>,
    pub dm_channels: Vec<DiscordChannel>,
    pub relationships: Vec<Relationship>,
    pub users: HashMap<String, DiscordUser>,
    pub presences: HashMap<String, UserPresence>,
    pub read_states: HashMap<String, (Option<String>, u32)>,
}

#[derive(Debug)]
pub enum GatewayEvent {
    Status(String),
    Ready(Box<ReadyData>),
    GuildFoldersUpdated(Vec<GuildFolder>),
    MessageCreate {
        message: Box<DiscordMessage>,
        ping: Option<PingNotification>,
    },
    MessageUpdate {
        channel_id: String,
        message_id: String,
        content: Option<String>,
        edited_timestamp: Option<String>,
        embeds: Option<Vec<DiscordEmbed>>,
        components: Option<Vec<MessageComponent>>,
    },
    MessageDelete {
        channel_id: String,
        message_id: String,
    },
    ReactionDelta {
        channel_id: String,
        message_id: String,
        emoji_name: String,
        emoji_id: Option<String>,
        user_id: String,
        added: bool,
    },
    TypingStart {
        channel_id: String,
        user_id: String,
        username: Option<String>,
    },
    PresenceUpdate {
        user_id: String,
        presence: UserPresence,
    },
    VoiceStateUpdate {
        guild_id: String,
        channel_id: Option<String>,
        user_id: String,
        user: Option<DiscordUser>,
    },
    MemberListUpdate {
        guild_id: String,
        rows: Vec<MemberListRow>,
        users: Vec<DiscordUser>,
        presences: Vec<(String, UserPresence)>,
    },
    ChannelUpsert(Box<DiscordChannel>),
    ChannelDelete {
        guild_id: Option<String>,
        channel_id: String,
    },
    AuthRejected,
}

#[derive(Debug)]
pub enum GatewayCommand {
    /// Subscribe to a guild channel's lazy member list (OP 14)
    SubscribeGuild { guild_id: String, channel_id: String },
    /// Update own presence (online/idle/dnd/invisible)
    UpdatePresence(PresenceStatus),
}

pub struct GatewayHandle {
    stop_tx: watch::Sender<bool>,
    cmd_tx: mpsc::UnboundedSender<GatewayCommand>,
}

impl GatewayHandle {
    pub fn subscribe_guild(&self, guild_id: String, channel_id: String) {
        let _ = self
            .cmd_tx
            .send(GatewayCommand::SubscribeGuild { guild_id, channel_id });
    }

    pub fn update_presence(&self, status: PresenceStatus) {
        let _ = self.cmd_tx.send(GatewayCommand::UpdatePresence(status));
    }

    pub fn stop(self) {
        let _ = self.stop_tx.send(true);
    }
}

#[derive(Debug, Default)]
struct LocalGatewayState {
    self_user_id: String,
    guild_names: HashMap<String, String>,
    self_roles_by_guild: HashMap<String, HashSet<String>>,
    alert_on_everyone: bool,
}

impl LocalGatewayState {
    fn evaluate_ping(&self, d: &Value, msg: &DiscordMessage) -> Option<PingNotification> {
        if self.self_user_id.is_empty() || msg.author.id == self.self_user_id {
            return None;
        }
        let guild_id = msg.guild_id.clone();
        let is_dm = guild_id.is_none();
        let direct_mention = d
            .get("mentions")
            .and_then(Value::as_array)
            .is_some_and(|arr| {
                arr.iter()
                    .any(|u| u.get("id").and_then(Value::as_str) == Some(self.self_user_id.as_str()))
            });
        let everyone = self.alert_on_everyone
            && d.get("mention_everyone")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let role_mention = if let Some(gid) = &guild_id {
            self.self_roles_by_guild.get(gid).is_some_and(|my_roles| {
                d.get("mention_roles")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .any(|r| my_roles.contains(r))
                    })
            })
        } else {
            false
        };
        let reply_to_me = d
            .get("referenced_message")
            .and_then(|rm| rm.get("author"))
            .and_then(|a| a.get("id"))
            .and_then(Value::as_str)
            == Some(self.self_user_id.as_str());

        if !(is_dm || direct_mention || everyone || role_mention || reply_to_me) {
            return None;
        }

        let context_label = match &guild_id {
            Some(gid) => self
                .guild_names
                .get(gid)
                .cloned()
                .unwrap_or_else(|| "Server".to_string()),
            None => "Direct Message".to_string(),
        };

        let mut preview = msg.content.trim().replace('\n', " ");
        if preview.is_empty() {
            preview = if !msg.attachments.is_empty() {
                "Sent an attachment".to_string()
            } else if !msg.embeds.is_empty() {
                "Sent an embed".to_string()
            } else {
                "Pinged you".to_string()
            };
        }
        if preview.chars().count() > 140 {
            preview = format!("{}...", preview.chars().take(137).collect::<String>());
        }

        Some(PingNotification {
            author: msg.author.display_name().to_string(),
            context_label,
            preview,
            channel_id: msg.channel_id.clone(),
            guild_id,
        })
    }
}

pub fn spawn_gateway<F>(
    rt: &tokio::runtime::Handle,
    token: String,
    alert_on_everyone: bool,
    on_event: F,
) -> GatewayHandle
where
    F: Fn(GatewayEvent) + Send + Sync + 'static,
{
    let (stop_tx, stop_rx) = watch::channel(false);
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let on_event = Arc::new(on_event);

    rt.spawn(async move {
        run_gateway_loop(token, alert_on_everyone, stop_rx, cmd_rx, on_event).await;
    });

    GatewayHandle { stop_tx, cmd_tx }
}

async fn run_gateway_loop<F>(
    token: String,
    alert_on_everyone: bool,
    mut stop_rx: watch::Receiver<bool>,
    mut cmd_rx: mpsc::UnboundedReceiver<GatewayCommand>,
    on_event: Arc<F>,
) where
    F: Fn(GatewayEvent) + Send + Sync + 'static,
{
    let mut backoff = Duration::from_secs(1);
    let mut resume_url: Option<String> = None;
    let mut session_id: Option<String> = None;
    let mut last_seq: Option<u64> = None;
    let mut local_state = LocalGatewayState {
        alert_on_everyone,
        ..Default::default()
    };

    while !*stop_rx.borrow() {
        on_event(GatewayEvent::Status("Connecting...".to_string()));
        let url = resume_url
            .as_deref()
            .map(|u| {
                if u.contains("encoding=json") {
                    u.to_string()
                } else {
                    format!(
                        "{}/?v=9&encoding=json&compress=zlib-stream",
                        u.trim_end_matches('/')
                    )
                }
            })
            .unwrap_or_else(|| DISCORD_GATEWAY_URL.to_string());

        let (outcome, established) = run_single_session(
            &url,
            &token,
            &mut session_id,
            &mut resume_url,
            &mut last_seq,
            &mut local_state,
            &mut stop_rx,
            &mut cmd_rx,
            &on_event,
        )
        .await;

        if established {
            backoff = Duration::from_secs(1);
        }

        match outcome {
            SessionOutcome::Stopped => break,
            SessionOutcome::AuthRejected => {
                on_event(GatewayEvent::AuthRejected);
                break;
            }
            SessionOutcome::ResetAndReconnect => {
                session_id = None;
                resume_url = None;
                last_seq = None;
                backoff = Duration::from_secs(1);
            }
            SessionOutcome::Reconnect(reason) => {
                on_event(GatewayEvent::Status(format!("Reconnecting ({reason})...")));
            }
        }

        if *stop_rx.borrow() {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {}
            _ = stop_rx.changed() => break,
        }
        backoff = (backoff * 2).min(Duration::from_secs(15));
    }
}

enum SessionOutcome {
    Stopped,
    AuthRejected,
    Reconnect(String),
    ResetAndReconnect,
}

#[allow(clippy::too_many_arguments)]
async fn run_single_session<F>(
    url: &str,
    token: &str,
    session_id: &mut Option<String>,
    resume_url: &mut Option<String>,
    last_seq: &mut Option<u64>,
    local_state: &mut LocalGatewayState,
    stop_rx: &mut watch::Receiver<bool>,
    cmd_rx: &mut mpsc::UnboundedReceiver<GatewayCommand>,
    on_event: &Arc<F>,
) -> (SessionOutcome, bool)
where
    F: Fn(GatewayEvent) + Send + Sync + 'static,
{
    let mut req = match url.into_client_request() {
        Ok(r) => r,
        Err(e) => return (SessionOutcome::Reconnect(format!("bad url: {e}")), false),
    };
    if let Ok(origin) = "https://discord.com".parse() {
        req.headers_mut().insert("Origin", origin);
    }
    if let Ok(ua) = WS_USER_AGENT.parse() {
        req.headers_mut().insert("User-Agent", ua);
    }

    let ws = match connect_async(req).await {
        Ok((stream, _)) => stream,
        Err(e) => return (SessionOutcome::Reconnect(format!("net: {e}")), false),
    };
    on_event(GatewayEvent::Status("Authenticating...".to_string()));

    let (mut write, mut read) = ws.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();

    let writer_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if write.send(msg).await.is_err() {
                break;
            }
        }
    });

    let seq_atomic = Arc::new(AtomicU64::new(last_seq.unwrap_or(0)));
    let has_seq = Arc::new(AtomicBool::new(last_seq.is_some()));
    let mut hb_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut established = false;

    // Persistent zlib-stream inflater for the lifetime of this WebSocket session
    let mut inflater = Decompress::new(true);
    let mut compressed_buf: Vec<u8> = Vec::with_capacity(16 * 1024);

    let outcome = loop {
        tokio::select! {
            _ = stop_rx.changed() => {
                break SessionOutcome::Stopped;
            }
            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    GatewayCommand::SubscribeGuild { guild_id, channel_id } => {
                        // Modern OP 37 (GUILD_SUBSCRIPTIONS_BULK) matching capabilities: 30717
                        // (legacy OP 14 can trigger disconnects on modern Discord Gateway sessions)
                        let payload = json!({
                            "op": 37,
                            "d": {
                                "subscriptions": {
                                    guild_id: {
                                        "typing": true,
                                        "threads": true,
                                        "activities": true,
                                        "channels": {
                                            channel_id: [[0, 99]]
                                        }
                                    }
                                }
                            }
                        });
                        let _ = out_tx.send(Message::Text(payload.to_string().into()));
                    }
                    GatewayCommand::UpdatePresence(status) => {
                        let s = match status {
                            PresenceStatus::Online => "online",
                            PresenceStatus::Idle => "idle",
                            PresenceStatus::Dnd => "dnd",
                            PresenceStatus::Offline => "invisible",
                        };
                        let payload = json!({
                            "op": 3,
                            "d": {
                                "status": s,
                                "since": 0,
                                "activities": [],
                                "afk": false
                            }
                        });
                        let _ = out_tx.send(Message::Text(payload.to_string().into()));
                    }
                }
            }
            next = read.next() => {
                let Some(frame) = next else {
                    break SessionOutcome::Reconnect("eof".to_string());
                };
                let raw_json = match frame {
                    Ok(Message::Text(t)) => t.to_string(),
                    Ok(Message::Binary(bin)) => {
                        compressed_buf.extend_from_slice(&bin);
                        if compressed_buf.len() < 4
                            || compressed_buf[compressed_buf.len() - 4..] != ZLIB_SUFFIX
                        {
                            continue;
                        }
                        let Some(decompressed) = inflate_zlib_packet(&mut inflater, &compressed_buf) else {
                            compressed_buf.clear();
                            break SessionOutcome::Reconnect("zlib".to_string());
                        };
                        compressed_buf.clear();
                        decompressed
                    }
                    Ok(Message::Ping(p)) => {
                        let _ = out_tx.send(Message::Pong(p));
                        continue;
                    }
                    Ok(Message::Close(cf)) => {
                        let code_info = if let Some(frame) = cf {
                            let code: u16 = frame.code.into();
                            if matches!(code, 4004 | 4010 | 4011 | 4013 | 4014) {
                                break SessionOutcome::AuthRejected;
                            }
                            if matches!(code, 4003 | 4007 | 4009) {
                                break SessionOutcome::ResetAndReconnect;
                            }
                            format!("close {code}")
                        } else {
                            "closed".to_string()
                        };
                        break SessionOutcome::Reconnect(code_info);
                    }
                    Ok(_) => continue,
                    Err(e) => break SessionOutcome::Reconnect(format!("ws: {e}")),
                };

                let Ok(val) = serde_json::from_str::<Value>(&raw_json) else {
                    continue;
                };

                if let Some(s) = val.get("s").and_then(Value::as_u64) {
                    seq_atomic.store(s, Ordering::Relaxed);
                    has_seq.store(true, Ordering::Relaxed);
                    *last_seq = Some(s);
                }

                let op = val.get("op").and_then(Value::as_u64).unwrap_or(999);
                match op {
                    10 => {
                        let interval_ms = val
                            .get("d")
                            .and_then(|d| d.get("heartbeat_interval"))
                            .and_then(Value::as_u64)
                            .unwrap_or(41_250)
                            .clamp(5_000, 120_000);

                        if let Some(old) = hb_task.take() {
                            old.abort();
                        }
                        let hb_tx = out_tx.clone();
                        let hb_seq = Arc::clone(&seq_atomic);
                        let hb_has = Arc::clone(&has_seq);
                        hb_task = Some(tokio::spawn(async move {
                            // Send an early jittered first heartbeat, then every interval_ms
                            let first_delay = (interval_ms / 4).min(8_000);
                            tokio::time::sleep(Duration::from_millis(first_delay)).await;
                            loop {
                                let d = if hb_has.load(Ordering::Relaxed) {
                                    Value::from(hb_seq.load(Ordering::Relaxed))
                                } else {
                                    Value::Null
                                };
                                if hb_tx
                                    .send(Message::Text(json!({ "op": 1, "d": d }).to_string().into()))
                                    .is_err()
                                {
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(interval_ms)).await;
                            }
                        }));

                        if let (Some(sid), Some(seq)) = (session_id.as_deref(), *last_seq) {
                            let resume = json!({
                                "op": 6,
                                "d": {
                                    "token": token,
                                    "session_id": sid,
                                    "seq": seq
                                }
                            });
                            let _ = out_tx.send(Message::Text(resume.to_string().into()));
                        } else {
                            let identify = json!({
                                "op": 2,
                                "d": {
                                    "token": token,
                                    "capabilities": 30717,
                                    "properties": {
                                        "os": "Windows",
                                        "browser": "Chrome",
                                        "device": "",
                                        "system_locale": "en-US",
                                        "browser_user_agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
                                        "browser_version": "131.0.0.0",
                                        "os_version": "10",
                                        "release_channel": "stable",
                                        "client_build_number": 351_240
                                    },
                                    "presence": {
                                        "status": "online",
                                        "since": 0,
                                        "activities": [],
                                        "afk": false
                                    },
                                    "compress": false,
                                    "client_state": {
                                        "guild_versions": {}
                                    }
                                }
                            });
                            let _ = out_tx.send(Message::Text(identify.to_string().into()));
                        }
                    }
                    1 => {
                        let d = if has_seq.load(Ordering::Relaxed) {
                            Value::from(seq_atomic.load(Ordering::Relaxed))
                        } else {
                            Value::Null
                        };
                        let _ = out_tx.send(Message::Text(json!({ "op": 1, "d": d }).to_string().into()));
                    }
                    7 => break SessionOutcome::Reconnect("op7".to_string()),
                    9 => {
                        let resumable = val.get("d").and_then(Value::as_bool).unwrap_or(false);
                        if resumable {
                            break SessionOutcome::Reconnect("op9".to_string());
                        } else {
                            break SessionOutcome::ResetAndReconnect;
                        }
                    }
                    0 => {
                        let t = val.get("t").and_then(Value::as_str).unwrap_or_default();
                        if t == "READY" || t == "RESUMED" {
                            established = true;
                            if t == "RESUMED" {
                                on_event(GatewayEvent::Status("Connected".to_string()));
                            }
                        }
                        let Some(d) = val.get("d") else {
                            continue;
                        };
                        handle_dispatch(t, d, session_id, resume_url, local_state, on_event);
                    }
                    _ => {}
                }
            }
        }
    };

    if let Some(hb) = hb_task {
        hb.abort();
    }
    writer_task.abort();
    (outcome, established)
}

/// Decompresses a complete Discord `zlib-stream` packet (ending in `00 00 FF FF`),
/// draining ALL buffered output until `miniz_oxide` reports zero progress (`delta_in == 0 &&
/// delta_out == 0`) or `Status::StreamEnd`, preventing early-break stream desyncs!
fn inflate_zlib_packet(inflater: &mut Decompress, input: &[u8]) -> Option<String> {
    let mut output = Vec::with_capacity(input.len().saturating_mul(4).max(1024));
    let mut chunk = [0u8; 32 * 1024];
    let mut consumed = 0usize;

    loop {
        let before_in = inflater.total_in();
        let before_out = inflater.total_out();
        let status = inflater
            .decompress(&input[consumed..], &mut chunk, FlushDecompress::Sync)
            .ok()?;
        let delta_in = (inflater.total_in() - before_in) as usize;
        let delta_out = (inflater.total_out() - before_out) as usize;
        consumed += delta_in;
        output.extend_from_slice(&chunk[..delta_out]);
        if matches!(status, flate2::Status::StreamEnd) {
            break;
        }
        if delta_in == 0 && delta_out == 0 {
            break;
        }
    }

    String::from_utf8(output).ok()
}

fn parse_presence(v: &Value) -> UserPresence {
    let status = v
        .get("status")
        .and_then(Value::as_str)
        .map(PresenceStatus::from_str_status)
        .unwrap_or(PresenceStatus::Offline);
    let mut custom_status = None;
    let mut activity_name = None;
    if let Some(acts) = v.get("activities").and_then(Value::as_array) {
        for a in acts {
            let kind = a.get("type").and_then(Value::as_u64).unwrap_or(99);
            if kind == 4 {
                if let Some(st) = a.get("state").and_then(Value::as_str) {
                    if !st.is_empty() {
                        custom_status = Some(st.to_string());
                    }
                }
            } else if activity_name.is_none() {
                if let Some(name) = a.get("name").and_then(Value::as_str) {
                    if !name.is_empty() {
                        activity_name = Some(name.to_string());
                    }
                }
            }
        }
    }
    UserPresence {
        status,
        custom_status,
        activity_name,
    }
}

fn handle_dispatch<F>(
    event_name: &str,
    d: &Value,
    session_id: &mut Option<String>,
    resume_url: &mut Option<String>,
    local: &mut LocalGatewayState,
    on_event: &Arc<F>,
) where
    F: Fn(GatewayEvent) + Send + Sync + 'static,
{
    match event_name {
        "READY" => {
            if let Some(sid) = d.get("session_id").and_then(Value::as_str) {
                *session_id = Some(sid.to_string());
            }
            if let Some(rurl) = d.get("resume_gateway_url").and_then(Value::as_str) {
                *resume_url = Some(rurl.to_string());
            }

            let self_user = d.get("user").map(parse_user).unwrap_or_default();
            local.self_user_id = self_user.id.clone();

            let mut users: HashMap<String, DiscordUser> = HashMap::new();
            users.insert(self_user.id.clone(), self_user.clone());

            if let Some(arr) = d.get("users").and_then(Value::as_array) {
                for u in arr {
                    let parsed = parse_user(u);
                    if !parsed.id.is_empty() {
                        users.insert(parsed.id.clone(), parsed);
                    }
                }
            }

            let mut guilds = Vec::new();
            local.guild_names.clear();
            local.self_roles_by_guild.clear();

            let merged_members = d.get("merged_members").and_then(Value::as_array);
            if let Some(arr) = d.get("guilds").and_then(Value::as_array) {
                for (idx, g) in arr.iter().enumerate() {
                    let mut guild = parse_guild(g);
                    if let Some(mm) = merged_members
                        .and_then(|m| m.get(idx))
                        .and_then(Value::as_array)
                    {
                        for mem in mm {
                            let uid = mem
                                .get("user_id")
                                .and_then(Value::as_str)
                                .unwrap_or(&self_user.id);
                            if let Some(rids) = mem.get("roles").and_then(Value::as_array) {
                                let role_vec: Vec<String> = rids
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect();
                                if uid == self_user.id {
                                    local
                                        .self_roles_by_guild
                                        .insert(guild.id.clone(), role_vec.iter().cloned().collect());
                                }
                                guild.member_roles.insert(uid.to_string(), role_vec);
                            }
                            if let Some(nick) = mem.get("nick").and_then(Value::as_str) {
                                if !nick.is_empty() {
                                    guild.member_nicks.insert(uid.to_string(), nick.to_string());
                                }
                            }
                        }
                    }
                    local.guild_names.insert(guild.id.clone(), guild.name.clone());
                    guilds.push(guild);
                }
            }

            let mut dm_channels = Vec::new();
            if let Some(arr) = d.get("private_channels").and_then(Value::as_array) {
                for ch in arr {
                    let mut parsed = parse_channel(ch, None);
                    // Resolve recipient_ids from READY.users if recipients array wasn't inlined
                    if parsed.recipients.is_empty() {
                        if let Some(rids) = ch.get("recipient_ids").and_then(Value::as_array) {
                            for rid in rids.iter().filter_map(Value::as_str) {
                                if let Some(u) = users.get(rid) {
                                    parsed.recipients.push(u.clone());
                                }
                            }
                        }
                    }
                    for r in &parsed.recipients {
                        users.entry(r.id.clone()).or_insert_with(|| r.clone());
                    }
                    dm_channels.push(parsed);
                }
            }
            dm_channels.sort_by(|a, b| {
                let ka = a
                    .last_message_id
                    .as_deref()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let kb = b
                    .last_message_id
                    .as_deref()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                kb.cmp(&ka)
            });

            let mut relationships = Vec::new();
            if let Some(arr) = d.get("relationships").and_then(Value::as_array) {
                for r in arr {
                    let id = r.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                    let kind = r.get("type").and_then(Value::as_u64).unwrap_or(0) as u8;
                    let uid = r
                        .get("user_id")
                        .and_then(Value::as_str)
                        .unwrap_or(&id);
                    let user = r
                        .get("user")
                        .map(parse_user)
                        .or_else(|| users.get(uid).cloned())
                        .unwrap_or_else(|| DiscordUser {
                            id: uid.to_string(),
                            username: format!("user-{}", safe_prefix(uid, 6)),
                            ..Default::default()
                        });
                    if !user.id.is_empty() {
                        users.entry(user.id.clone()).or_insert_with(|| user.clone());
                        relationships.push(Relationship { id, kind, user });
                    }
                }
            }

            let mut presences = HashMap::new();
            if let Some(arr) = d
                .get("merged_presences")
                .and_then(|m| m.get("friends"))
                .and_then(Value::as_array)
            {
                for p in arr {
                    if let Some(uid) = p
                        .get("user_id")
                        .or_else(|| p.get("user").and_then(|u| u.get("id")))
                        .and_then(Value::as_str)
                    {
                        presences.insert(uid.to_string(), parse_presence(p));
                    }
                }
            }

            let mut read_states = HashMap::new();
            let rs_entries = d
                .get("read_state")
                .and_then(|rs| rs.get("entries").and_then(Value::as_array).or_else(|| rs.as_array()));
            if let Some(entries) = rs_entries {
                for e in entries {
                    if let Some(cid) = e.get("id").and_then(Value::as_str) {
                        let last = e
                            .get("last_message_id")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        let mentions = e.get("mention_count").and_then(Value::as_u64).unwrap_or(0) as u32;
                        read_states.insert(cid.to_string(), (last, mentions));
                    }
                }
            }

            let mut guild_folders = d
                .get("user_settings_proto")
                .and_then(Value::as_str)
                .map(parse_user_settings_proto_guild_folders)
                .unwrap_or_default();

            // Fallback to legacy JSON `user_settings.guild_folders` when present
            if guild_folders.is_empty() {
                if let Some(arr) = d
                    .get("user_settings")
                    .and_then(|us| us.get("guild_folders"))
                    .and_then(Value::as_array)
                {
                    for f in arr {
                        let guild_ids: Vec<String> = f
                            .get("guild_ids")
                            .and_then(Value::as_array)
                            .map(|ids| {
                                ids.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        if guild_ids.is_empty() {
                            continue;
                        }
                        let id = f.get("id").and_then(|v| {
                            v.as_i64()
                                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                        });
                        let name = f
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let color = f.get("color").and_then(Value::as_u64).map(|c| c as u32);
                        guild_folders.push(GuildFolder {
                            id,
                            name,
                            color,
                            guild_ids,
                        });
                    }
                }
            }

            on_event(GatewayEvent::Status("Connected".to_string()));
            on_event(GatewayEvent::Ready(Box::new(ReadyData {
                self_user,
                guilds,
                guild_folders,
                dm_channels,
                relationships,
                users,
                presences,
                read_states,
            })));
        }
        "USER_SETTINGS_PROTO_UPDATE" => {
            if let Some(proto_b64) = d
                .get("settings")
                .and_then(|s| s.get("proto"))
                .and_then(Value::as_str)
            {
                let folders = parse_user_settings_proto_guild_folders(proto_b64);
                if !folders.is_empty() {
                    on_event(GatewayEvent::GuildFoldersUpdated(folders));
                }
            }
        }
        "READY_SUPPLEMENTAL" => {
            if let Some(mp) = d.get("merged_presences") {
                if let Some(arr) = mp.get("friends").and_then(Value::as_array) {
                    for p in arr {
                        if let Some(uid) = p.get("user_id").and_then(Value::as_str) {
                            on_event(GatewayEvent::PresenceUpdate {
                                user_id: uid.to_string(),
                                presence: parse_presence(p),
                            });
                        }
                    }
                }
                if let Some(g_arrs) = mp.get("guilds").and_then(Value::as_array) {
                    for g_list in g_arrs {
                        if let Some(entries) = g_list.as_array() {
                            for p in entries {
                                if let Some(uid) = p.get("user_id").and_then(Value::as_str) {
                                    on_event(GatewayEvent::PresenceUpdate {
                                        user_id: uid.to_string(),
                                        presence: parse_presence(p),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        "MESSAGE_CREATE" => {
            let msg = parse_message(d, &local.self_user_id);
            let ping = local.evaluate_ping(d, &msg);
            on_event(GatewayEvent::MessageCreate {
                message: Box::new(msg),
                ping,
            });
        }
        "MESSAGE_UPDATE" => {
            let channel_id = d
                .get("channel_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let message_id = d
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let content = d.get("content").and_then(Value::as_str).map(str::to_string);
            let edited_timestamp = d
                .get("edited_timestamp")
                .and_then(Value::as_str)
                .map(str::to_string);
            let embeds = if d.get("embeds").is_some() {
                Some(parse_message(d, &local.self_user_id).embeds)
            } else {
                None
            };
            let components = if d.get("components").is_some() {
                Some(parse_components(d.get("components")))
            } else {
                None
            };
            if !channel_id.is_empty() && !message_id.is_empty() {
                on_event(GatewayEvent::MessageUpdate {
                    channel_id,
                    message_id,
                    content,
                    edited_timestamp,
                    embeds,
                    components,
                });
            }
        }
        "MESSAGE_DELETE" => {
            let channel_id = d
                .get("channel_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let message_id = d
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if !channel_id.is_empty() && !message_id.is_empty() {
                on_event(GatewayEvent::MessageDelete {
                    channel_id,
                    message_id,
                });
            }
        }
        "MESSAGE_REACTION_ADD" | "MESSAGE_REACTION_REMOVE" => {
            let added = event_name == "MESSAGE_REACTION_ADD";
            let channel_id = d
                .get("channel_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let message_id = d
                .get("message_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let user_id = d
                .get("user_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let emoji_name = d
                .get("emoji")
                .and_then(|e| e.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_string();
            let emoji_id = d
                .get("emoji")
                .and_then(|e| e.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string);
            if !channel_id.is_empty() && !message_id.is_empty() {
                on_event(GatewayEvent::ReactionDelta {
                    channel_id,
                    message_id,
                    emoji_name,
                    emoji_id,
                    user_id,
                    added,
                });
            }
        }
        "TYPING_START" => {
            let channel_id = d
                .get("channel_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let user_id = d
                .get("user_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let username = d
                .get("member")
                .and_then(|m| {
                    m.get("nick")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            m.get("user")
                                .and_then(|u| u.get("global_name").or_else(|| u.get("username")))
                                .and_then(Value::as_str)
                        })
                })
                .map(str::to_string);
            if !channel_id.is_empty() && !user_id.is_empty() && user_id != local.self_user_id {
                on_event(GatewayEvent::TypingStart {
                    channel_id,
                    user_id,
                    username,
                });
            }
        }
        "PRESENCE_UPDATE" => {
            if let Some(uid) = d
                .get("user")
                .and_then(|u| u.get("id"))
                .and_then(Value::as_str)
            {
                on_event(GatewayEvent::PresenceUpdate {
                    user_id: uid.to_string(),
                    presence: parse_presence(d),
                });
            }
        }
        "VOICE_STATE_UPDATE" => {
            if let (Some(gid), Some(uid)) = (
                d.get("guild_id").and_then(Value::as_str),
                d.get("user_id").and_then(Value::as_str),
            ) {
                let cid = d
                    .get("channel_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let user = d.get("member").and_then(|m| m.get("user")).map(parse_user);
                on_event(GatewayEvent::VoiceStateUpdate {
                    guild_id: gid.to_string(),
                    channel_id: cid,
                    user_id: uid.to_string(),
                    user,
                });
            }
        }
        "GUILD_MEMBER_LIST_UPDATE" => {
            let Some(guild_id) = d.get("guild_id").and_then(Value::as_str) else {
                return;
            };
            let mut rows = Vec::new();
            let mut users = Vec::new();
            let mut presences = Vec::new();

            if let Some(ops) = d.get("ops").and_then(Value::as_array) {
                for op in ops {
                    if op.get("op").and_then(Value::as_str) == Some("SYNC") {
                        if let Some(items) = op.get("items").and_then(Value::as_array) {
                            for item in items {
                                if let Some(grp) = item.get("group") {
                                    let id = grp
                                        .get("id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("online");
                                    let count =
                                        grp.get("count").and_then(Value::as_u64).unwrap_or(0)
                                            as usize;
                                    let label = match id {
                                        "online" => "ONLINE".to_string(),
                                        "offline" => "OFFLINE".to_string(),
                                        other => other.to_string(),
                                    };
                                    rows.push(MemberListRow::Group { label, count });
                                } else if let Some(mem) = item.get("member") {
                                    if let Some(u_val) = mem.get("user") {
                                        let u = parse_user(u_val);
                                        let uid = u.id.clone();
                                        let nick = mem
                                            .get("nick")
                                            .and_then(Value::as_str)
                                            .filter(|s| !s.is_empty())
                                            .map(str::to_string);
                                        if let Some(p) = mem.get("presence") {
                                            presences.push((uid.clone(), parse_presence(p)));
                                        }
                                        users.push(u);
                                        rows.push(MemberListRow::Member {
                                            user_id: uid,
                                            nick,
                                            role_color: None,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if !rows.is_empty() {
                on_event(GatewayEvent::MemberListUpdate {
                    guild_id: guild_id.to_string(),
                    rows,
                    users,
                    presences,
                });
            }
        }
        "CHANNEL_CREATE" | "CHANNEL_UPDATE" => {
            let ch = parse_channel(d, None);
            if !ch.id.is_empty() {
                on_event(GatewayEvent::ChannelUpsert(Box::new(ch)));
            }
        }
        "CHANNEL_DELETE" => {
            if let Some(cid) = d.get("id").and_then(Value::as_str) {
                on_event(GatewayEvent::ChannelDelete {
                    guild_id: d.get("guild_id").and_then(Value::as_str).map(str::to_string),
                    channel_id: cid.to_string(),
                });
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compress, Compression, FlushCompress};

    fn compress_sync_packet(comp: &mut Compress, raw: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(raw.len() + 64);
        let mut buf = [0u8; 4096];
        let mut consumed = 0usize;
        while consumed < raw.len() {
            let before_in = comp.total_in();
            let before_out = comp.total_out();
            comp.compress(&raw[consumed..], &mut buf, FlushCompress::None)
                .unwrap();
            consumed += (comp.total_in() - before_in) as usize;
            let dout = (comp.total_out() - before_out) as usize;
            out.extend_from_slice(&buf[..dout]);
        }
        // Flush exactly one Z_SYNC_FLUSH marker (00 00 FF FF)
        loop {
            let before_out = comp.total_out();
            comp.compress(&[], &mut buf, FlushCompress::Sync).unwrap();
            let dout = (comp.total_out() - before_out) as usize;
            out.extend_from_slice(&buf[..dout]);
            if dout < buf.len() {
                break;
            }
        }
        out
    }

    #[test]
    fn inflate_large_multi_chunk_zlib_stream() {
        let mut comp = Compress::new(Compression::default(), true);
        let mut decomp = Decompress::new(true);

        // Simulate a 250 KB Discord READY payload (highly compressible -> single small input chunk,
        // huge multi-chunk output that used to truncate at 16 KB!)
        let big_payload = format!(
            "{{\"op\":0,\"t\":\"READY\",\"d\":{{\"pad\":\"{}\"}}}}",
            "abcdefghij0123456789".repeat(12_500)
        );
        let p1 = compress_sync_packet(&mut comp, big_payload.as_bytes());
        assert!(p1.ends_with(&ZLIB_SUFFIX));
        let out1 = inflate_zlib_packet(&mut decomp, &p1).expect("first big packet must decode");
        assert_eq!(out1, big_payload);

        // Second packet over the SAME persistent zlib-stream inflater
        let p2_raw = r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"123","content":"hello"}}"#;
        let p2 = compress_sync_packet(&mut comp, p2_raw.as_bytes());
        let out2 = inflate_zlib_packet(&mut decomp, &p2).expect("second packet must stay synced");
        assert_eq!(out2, p2_raw);
    }

    #[test]
    fn inflate_many_mixed_packets_stays_synced() {
        let mut comp = Compress::new(Compression::default(), true);
        let mut decomp = Decompress::new(true);

        // Mix of tiny, medium, huge compressible, and pseudo-random incompressible packets
        let mut pseudo_random = String::with_capacity(65_536);
        let mut seed = 0x1234_5678_9abc_def0u64;
        for _ in 0..65_536 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let ch = (b'a' + ((seed >> 33) % 26) as u8) as char;
            pseudo_random.push(ch);
        }

        let payloads = vec![
            r#"{"op":10,"d":{"heartbeat_interval":41250}}"#.to_string(),
            format!("{{\"op\":0,\"t\":\"READY\",\"pad\":\"{}\"}}", "xyz12345".repeat(45_000)),
            format!("{{\"op\":0,\"t\":\"READY_SUPPLEMENTAL\",\"rnd\":\"{pseudo_random}\"}}"),
            r#"{"op":11}"#.to_string(),
            format!("{{\"op\":0,\"t\":\"MESSAGE_CREATE\",\"c\":\"{}\"}}", "hello world ".repeat(3_000)),
            r#"{"op":0,"t":"TYPING_START","d":{"channel_id":"1"}}"#.to_string(),
            format!("{{\"op\":0,\"t\":\"GUILD_MEMBER_LIST_UPDATE\",\"rnd\":\"{pseudo_random}\"}}"),
        ];

        for (i, raw) in payloads.iter().enumerate() {
            let compressed = compress_sync_packet(&mut comp, raw.as_bytes());
            assert!(compressed.ends_with(&ZLIB_SUFFIX), "packet {i} missing sync flush");
            let decoded = inflate_zlib_packet(&mut decomp, &compressed)
                .unwrap_or_else(|| panic!("packet {i} failed to inflate"));
            assert_eq!(&decoded, raw, "packet {i} mismatch");
        }
    }
}
