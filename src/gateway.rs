//! Pure-Rust ultra-lightweight Discord Gateway v10 Ping Daemon.
//!
//! When BuffCord enters Game Mode Hibernate (tabbing into a game), the entire WebView2
//! browser process is destroyed and ONLY this tiny async WebSocket listener runs in the
//! background (~4–8 MB total RAM, 0% GPU, ~0% CPU).
//!
//! Its sole job: listen for incoming Discord pings (@mentions, DMs, reply pings,
//! role mentions, and optional @everyone/@here) and immediately notify the user!

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio_tungstenite::{connect_async, tungstenite::Message};

const DISCORD_GATEWAY_URL: &str = "wss://gateway.discord.gg/?v=10&encoding=json";

#[derive(Debug, Clone)]
pub struct PingNotification {
    pub author: String,
    pub context_label: String,
    pub preview: String,
    pub channel_id: String,
    pub guild_id: Option<String>,
}

/// Handle to stop the running background Gateway ping listener cleanly.
pub struct GatewayHandle {
    stop_tx: watch::Sender<bool>,
}

impl GatewayHandle {
    pub fn stop(self) {
        let _ = self.stop_tx.send(true);
    }
}

/// Metadata learned from Discord `READY` to evaluate pings accurately with minimal RAM.
#[derive(Debug, Default)]
pub struct GatewayContext {
    pub self_user_id: String,
    pub guild_names: HashMap<String, String>,
    pub self_roles_by_guild: HashMap<String, HashSet<String>>,
    pub alert_on_everyone: bool,
}

impl GatewayContext {
    pub fn ingest_ready(&mut self, data: &Value) {
        if let Some(uid) = data
            .get("user")
            .and_then(|u| u.get("id"))
            .and_then(Value::as_str)
        {
            self.self_user_id = uid.to_string();
        }

        if let Some(guilds) = data.get("guilds").and_then(Value::as_array) {
            for g in guilds {
                let Some(gid) = g.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(name) = g
                    .get("properties")
                    .and_then(|p| p.get("name"))
                    .or_else(|| g.get("name"))
                    .and_then(Value::as_str)
                {
                    self.guild_names.insert(gid.to_string(), name.to_string());
                }

                // Extract our own roles in this guild if present in merged_members or members
                let mut roles = HashSet::new();
                if let Some(members) = g.get("members").and_then(Value::as_array) {
                    for m in members {
                        let uid = m
                            .get("user")
                            .and_then(|u| u.get("id"))
                            .or_else(|| m.get("user_id"))
                            .and_then(Value::as_str);
                        if uid != Some(self.self_user_id.as_str()) {
                            continue;
                        }
                        if let Some(rlist) = m.get("roles").and_then(Value::as_array) {
                            for r in rlist.iter().filter_map(Value::as_str) {
                                roles.insert(r.to_string());
                            }
                        }
                    }
                }
                if !roles.is_empty() {
                    self.self_roles_by_guild.insert(gid.to_string(), roles);
                }
            }
        }
    }

    /// Evaluates a Discord `MESSAGE_CREATE` payload and returns `Some(PingNotification)`
    /// if the message should ping the user.
    pub fn evaluate_message_create(&self, data: &Value) -> Option<PingNotification> {
        let author_obj = data.get("author")?;
        let author_id = author_obj.get("id").and_then(Value::as_str).unwrap_or("");
        if !self.self_user_id.is_empty() && author_id == self.self_user_id {
            return None;
        }

        let guild_id = data
            .get("guild_id")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let channel_id = data
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let is_dm = guild_id.is_none();

        let directly_mentioned = data
            .get("mentions")
            .and_then(Value::as_array)
            .is_some_and(|arr| {
                arr.iter().any(|m| {
                    m.get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| !self.self_user_id.is_empty() && id == self.self_user_id)
                })
            });

        let everyone_mentioned = self.alert_on_everyone
            && data
                .get("mention_everyone")
                .and_then(Value::as_bool)
                .unwrap_or(false);

        let role_mentioned = guild_id
            .as_deref()
            .and_then(|gid| self.self_roles_by_guild.get(gid))
            .is_some_and(|my_roles| {
                data.get("mention_roles")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .any(|rid| my_roles.contains(rid))
                    })
            });

        if !(is_dm || directly_mentioned || everyone_mentioned || role_mentioned) {
            return None;
        }

        let author = author_obj
            .get("global_name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| author_obj.get("username").and_then(Value::as_str))
            .unwrap_or("Someone")
            .to_string();

        let context_label = match &guild_id {
            None => "Direct Message".to_string(),
            Some(gid) => self
                .guild_names
                .get(gid)
                .cloned()
                .unwrap_or_else(|| "Server Mention".to_string()),
        };

        let raw_content = data.get("content").and_then(Value::as_str).unwrap_or("");
        let trimmed = raw_content.trim();
        let preview = if trimmed.is_empty() {
            if data
                .get("attachments")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
            {
                "[Sent an attachment]".to_string()
            } else if data
                .get("sticker_items")
                .and_then(Value::as_array)
                .is_some_and(|s| !s.is_empty())
            {
                "[Sent a sticker]".to_string()
            } else {
                "Pinged you!".to_string()
            }
        } else {
            truncate_preview(trimmed, 140)
        };

        Some(PingNotification {
            author,
            context_label,
            preview,
            channel_id,
            guild_id,
        })
    }
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let single_line: String = s
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    if single_line.chars().count() <= max_chars {
        single_line
    } else {
        let mut out: String = single_line.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Spawns the lightweight background Gateway ping daemon on the shared Tokio runtime.
pub fn spawn_ping_daemon<F>(
    runtime: &tokio::runtime::Handle,
    token: String,
    known_user_id: Option<String>,
    alert_on_everyone: bool,
    on_ping: F,
) -> GatewayHandle
where
    F: Fn(PingNotification) + Send + Sync + 'static,
{
    let (stop_tx, stop_rx) = watch::channel(false);
    let callback = Arc::new(on_ping);

    runtime.spawn(async move {
        let mut stop_rx = stop_rx;
        let mut backoff_secs = 2u64;

        loop {
            if *stop_rx.borrow() {
                break;
            }

            let session_result = run_gateway_session(
                &token,
                known_user_id.as_deref(),
                alert_on_everyone,
                Arc::clone(&callback),
                &mut stop_rx,
            )
            .await;

            if *stop_rx.borrow() {
                break;
            }

            match session_result {
                SessionOutcome::Unauthorized => {
                    // Token expired or invalid — don't hammer Discord Gateway
                    break;
                }
                SessionOutcome::Reconnect => {
                    let wait = Duration::from_secs(backoff_secs);
                    backoff_secs = (backoff_secs * 2).min(30);
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = stop_rx.changed() => {
                            if *stop_rx.borrow() {
                                break;
                            }
                        }
                    }
                }
            }
        }
    });

    GatewayHandle { stop_tx }
}

enum SessionOutcome {
    Reconnect,
    Unauthorized,
}

async fn run_gateway_session<F>(
    token: &str,
    known_user_id: Option<&str>,
    alert_on_everyone: bool,
    on_ping: Arc<F>,
    stop_rx: &mut watch::Receiver<bool>,
) -> SessionOutcome
where
    F: Fn(PingNotification) + Send + Sync + 'static,
{
    let ws_stream = tokio::select! {
        res = connect_async(DISCORD_GATEWAY_URL) => {
            match res {
                Ok((stream, _)) => stream,
                Err(_) => return SessionOutcome::Reconnect,
            }
        }
        _ = stop_rx.changed() => {
            return SessionOutcome::Reconnect;
        }
    };

    let (mut ws_sink, mut ws_read) = ws_stream.split();
    let seq = Arc::new(AtomicU64::new(0));
    let has_seq = Arc::new(AtomicBool::new(false));
    let mut ctx = GatewayContext {
        self_user_id: known_user_id.unwrap_or_default().to_string(),
        alert_on_everyone,
        ..Default::default()
    };

    let (hb_tx, mut hb_rx) = tokio::sync::mpsc::channel::<Message>(8);
    let mut hb_task: Option<tokio::task::JoinHandle<()>> = None;

    let outcome = loop {
        tokio::select! {
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() {
                    let _ = ws_sink.send(Message::Close(None)).await;
                    break SessionOutcome::Reconnect;
                }
            }
            Some(outbound) = hb_rx.recv() => {
                if ws_sink.send(outbound).await.is_err() {
                    break SessionOutcome::Reconnect;
                }
            }
            maybe_msg = ws_read.next() => {
                let Some(msg_res) = maybe_msg else {
                    break SessionOutcome::Reconnect;
                };
                let Ok(msg) = msg_res else {
                    break SessionOutcome::Reconnect;
                };
                match msg {
                    Message::Text(text) => {
                        let Ok(payload) = serde_json::from_str::<Value>(text.as_str()) else {
                            continue;
                        };
                        if let Some(s) = payload.get("s").and_then(Value::as_u64) {
                            seq.store(s, Ordering::Relaxed);
                            has_seq.store(true, Ordering::Relaxed);
                        }
                        let op = payload.get("op").and_then(Value::as_u64).unwrap_or(999);
                        match op {
                            // HELLO
                            10 => {
                                let interval_ms = payload
                                    .get("d")
                                    .and_then(|d| d.get("heartbeat_interval"))
                                    .and_then(Value::as_u64)
                                    .unwrap_or(41_250)
                                    .clamp(5_000, 120_000);

                                // Send Identify payload
                                let identify = json!({
                                    "op": 2,
                                    "d": {
                                        "token": token,
                                        "capabilities": 16381,
                                        "properties": {
                                            "os": "Windows",
                                            "browser": "Chrome",
                                            "device": ""
                                        },
                                        "presence": {
                                            "status": "online",
                                            "since": 0,
                                            "activities": [],
                                            "afk": false
                                        },
                                        "compress": false
                                    }
                                });
                                if ws_sink.send(Message::text(identify.to_string())).await.is_err() {
                                    break SessionOutcome::Reconnect;
                                }

                                // Spawn periodic heartbeat sender
                                if let Some(prev) = hb_task.take() {
                                    prev.abort();
                                }
                                let hb_sender = hb_tx.clone();
                                let seq_c = Arc::clone(&seq);
                                let has_seq_c = Arc::clone(&has_seq);
                                hb_task = Some(tokio::spawn(async move {
                                    let mut ticker = tokio::time::interval(Duration::from_millis(interval_ms));
                                    ticker.tick().await;
                                    loop {
                                        ticker.tick().await;
                                        let d_val = if has_seq_c.load(Ordering::Relaxed) {
                                            json!(seq_c.load(Ordering::Relaxed))
                                        } else {
                                            Value::Null
                                        };
                                        let hb = json!({ "op": 1, "d": d_val });
                                        if hb_sender.send(Message::text(hb.to_string())).await.is_err() {
                                            break;
                                        }
                                    }
                                }));
                            }
                            // Heartbeat request
                            1 => {
                                let d_val = if has_seq.load(Ordering::Relaxed) {
                                    json!(seq.load(Ordering::Relaxed))
                                } else {
                                    Value::Null
                                };
                                let hb = json!({ "op": 1, "d": d_val });
                                let _ = ws_sink.send(Message::text(hb.to_string())).await;
                            }
                            // Reconnect / Invalid Session
                            7 | 9 => {
                                break SessionOutcome::Reconnect;
                            }
                            // Dispatch
                            0 => {
                                let event_name = payload.get("t").and_then(Value::as_str).unwrap_or("");
                                if let Some(d) = payload.get("d") {
                                    match event_name {
                                        "READY" => ctx.ingest_ready(d),
                                        "MESSAGE_CREATE" => {
                                            if let Some(ping) = ctx.evaluate_message_create(d) {
                                                on_ping(ping);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    Message::Close(frame) => {
                        if let Some(cf) = frame {
                            let code: u16 = cf.code.into();
                            if code == 4004 {
                                break SessionOutcome::Unauthorized;
                            }
                        }
                        break SessionOutcome::Reconnect;
                    }
                    Message::Ping(data) => {
                        let _ = ws_sink.send(Message::Pong(data)).await;
                    }
                    _ => {}
                }
            }
        }
    };

    if let Some(t) = hb_task {
        t.abort();
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_dm_and_direct_mentions_ignores_self() {
        let mut ctx = GatewayContext {
            alert_on_everyone: true,
            ..Default::default()
        };
        ctx.ingest_ready(&json!({
            "user": { "id": "42" },
            "guilds": [{
                "id": "999",
                "name": "Buffer HQ",
                "members": [{ "user": { "id": "42" }, "roles": ["777"] }]
            }]
        }));

        // Self message ignored
        let self_msg = json!({
            "channel_id": "10",
            "author": { "id": "42", "username": "buffer" },
            "content": "testing myself"
        });
        assert!(ctx.evaluate_message_create(&self_msg).is_none());

        // Direct Message triggers ping
        let dm_msg = json!({
            "channel_id": "11",
            "author": { "id": "55", "username": "alex", "global_name": "Alex" },
            "content": "hop on valorant!"
        });
        let ping = ctx.evaluate_message_create(&dm_msg).expect("DM should ping");
        assert_eq!(ping.author, "Alex");
        assert_eq!(ping.context_label, "Direct Message");
        assert_eq!(ping.preview, "hop on valorant!");

        // Unrelated guild message does NOT ping
        let normal_guild = json!({
            "guild_id": "999",
            "channel_id": "12",
            "author": { "id": "55", "username": "alex" },
            "content": "just chatting",
            "mentions": [],
            "mention_roles": [],
            "mention_everyone": false
        });
        assert!(ctx.evaluate_message_create(&normal_guild).is_none());

        // Role mention triggers ping
        let role_ping = json!({
            "guild_id": "999",
            "channel_id": "12",
            "author": { "id": "55", "username": "alex" },
            "content": "raid time!",
            "mentions": [],
            "mention_roles": ["777"],
            "mention_everyone": false
        });
        let r = ctx
            .evaluate_message_create(&role_ping)
            .expect("role ping should notify");
        assert_eq!(r.context_label, "Buffer HQ");

        // Direct @mention triggers ping
        let direct = json!({
            "guild_id": "999",
            "channel_id": "12",
            "author": { "id": "55", "username": "alex" },
            "content": "hey <@42>",
            "mentions": [{ "id": "42" }],
            "mention_roles": [],
            "mention_everyone": false
        });
        assert!(ctx.evaluate_message_create(&direct).is_some());
    }
}
