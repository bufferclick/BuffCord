//! Pure-Rust official Discord QR Code Login (`wss://remote-auth-gateway.discord.gg/?v=2`).
//!
//! Generates an ephemeral RSA-2048 OAEP-SHA256 keypair, renders a native QR code right inside
//! BuffCord's Login screen, and receives the authenticated Discord session token directly
//! after the user approves on their Discord mobile app — zero browser, zero captcha!

use base64::{
    engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64URL},
    Engine as _,
};
use futures_util::{SinkExt, StreamExt};
use qrcode::{Color as QrColor, QrCode};
use rsa::{pkcs8::EncodePublicKey, Oaep, RsaPrivateKey, RsaPublicKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

const REMOTE_AUTH_URL: &str = "wss://remote-auth-gateway.discord.gg/?v=2";

#[derive(Debug, Clone)]
pub struct QrMatrix {
    pub width: usize,
    pub dark_modules: Vec<bool>,
}

#[derive(Debug, Clone)]
pub enum RemoteAuthEvent {
    QrReady(QrMatrix),
    Scanned { username: String },
    TokenReceived(String),
    Failed(String),
}

pub struct RemoteAuthHandle {
    stop_tx: watch::Sender<bool>,
}

impl RemoteAuthHandle {
    pub fn stop(self) {
        let _ = self.stop_tx.send(true);
    }
}

pub fn spawn_qr_login<F>(rt: &tokio::runtime::Handle, on_event: F) -> RemoteAuthHandle
where
    F: Fn(RemoteAuthEvent) + Send + Sync + 'static,
{
    let (stop_tx, stop_rx) = watch::channel(false);
    let on_event = Arc::new(on_event);
    rt.spawn(async move {
        run_qr_session(stop_rx, on_event).await;
    });
    RemoteAuthHandle { stop_tx }
}

async fn run_qr_session<F>(mut stop_rx: watch::Receiver<bool>, on_event: Arc<F>)
where
    F: Fn(RemoteAuthEvent) + Send + Sync + 'static,
{
    // Generate RSA-2048 keypair off the async executor thread so UI never stutters
    let key_res = tokio::task::spawn_blocking(|| {
        let mut rng = rand::rngs::OsRng;
        RsaPrivateKey::new(&mut rng, 2048)
    })
    .await;

    let Ok(Ok(priv_key)) = key_res else {
        on_event(RemoteAuthEvent::Failed(
            "Unable to initialize RSA keypair for QR login.".to_string(),
        ));
        return;
    };
    let pub_key = RsaPublicKey::from(&priv_key);
    let Ok(pub_der) = pub_key.to_public_key_der() else {
        on_event(RemoteAuthEvent::Failed("RSA public key encoding failed.".to_string()));
        return;
    };
    let encoded_pub_key = B64.encode(pub_der.as_bytes());

    let Ok(mut req) = REMOTE_AUTH_URL.into_client_request() else {
        on_event(RemoteAuthEvent::Failed("Invalid Remote Auth URL.".to_string()));
        return;
    };
    req.headers_mut()
        .insert("Origin", HeaderValue::from_static("https://discord.com"));

    let Ok((ws, _)) = tokio_tungstenite::connect_async(req).await else {
        on_event(RemoteAuthEvent::Failed(
            "Could not reach Discord Remote Auth gateway.".to_string(),
        ));
        return;
    };

    let (mut write, mut read) = ws.split();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if write.send(Message::Text(msg.into())).await.is_err() {
                break;
            }
        }
    });

    let mut hb_task: Option<tokio::task::JoinHandle<()>> = None;

    loop {
        tokio::select! {
            _ = stop_rx.changed() => break,
            frame = read.next() => {
                let Some(Ok(Message::Text(txt))) = frame else {
                    break;
                };
                let Ok(val) = serde_json::from_str::<Value>(&txt) else {
                    continue;
                };
                let op = val.get("op").and_then(Value::as_str).unwrap_or_default();
                match op {
                    "hello" => {
                        let interval_ms = val
                            .get("heartbeat_interval")
                            .and_then(Value::as_u64)
                            .unwrap_or(41_250);
                        let _ = tx.send(
                            json!({
                                "op": "init",
                                "encoded_public_key": encoded_pub_key
                            })
                            .to_string(),
                        );
                        let hb_tx = tx.clone();
                        hb_task = Some(tokio::spawn(async move {
                            let mut tick = tokio::time::interval(Duration::from_millis(interval_ms));
                            tick.tick().await;
                            loop {
                                tick.tick().await;
                                if hb_tx.send(r#"{"op":"heartbeat"}"#.to_string()).is_err() {
                                    break;
                                }
                            }
                        }));
                    }
                    "nonce_proof" => {
                        if let Some(enc) = val.get("encrypted_nonce").and_then(Value::as_str) {
                            if let Ok(cipher) = B64.decode(enc) {
                                if let Ok(plain) = priv_key.decrypt(Oaep::new::<Sha256>(), &cipher) {
                                    let hash = Sha256::digest(&plain);
                                    let proof = B64URL.encode(hash);
                                    let _ = tx.send(
                                        json!({
                                            "op": "nonce_proof",
                                            "proof": proof
                                        })
                                        .to_string(),
                                    );
                                }
                            }
                        }
                    }
                    "pending_remote_init" => {
                        if let Some(fp) = val.get("fingerprint").and_then(Value::as_str) {
                            let ra_url = format!("https://discord.com/ra/{fp}");
                            if let Ok(code) = QrCode::new(ra_url.as_bytes()) {
                                let w = code.width();
                                let dark_modules = code
                                    .to_colors()
                                    .into_iter()
                                    .map(|c| c == QrColor::Dark)
                                    .collect();
                                on_event(RemoteAuthEvent::QrReady(QrMatrix {
                                    width: w,
                                    dark_modules,
                                }));
                            }
                        }
                    }
                    "pending_ticket" => {
                        let mut username = "Discord User".to_string();
                        if let Some(enc) = val.get("encrypted_user_payload").and_then(Value::as_str) {
                            if let Ok(cipher) = B64.decode(enc) {
                                if let Ok(plain) = priv_key.decrypt(Oaep::new::<Sha256>(), &cipher) {
                                    if let Ok(s) = String::from_utf8(plain) {
                                        let parts: Vec<&str> = s.split(':').collect();
                                        if let Some(name) = parts.get(3) {
                                            if !name.is_empty() {
                                                username = (*name).to_string();
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        on_event(RemoteAuthEvent::Scanned { username });
                    }
                    "pending_login" => {
                        if let Some(ticket) = val.get("ticket").and_then(Value::as_str) {
                            match exchange_remote_auth_ticket(ticket, &priv_key).await {
                                Ok(token) => {
                                    on_event(RemoteAuthEvent::TokenReceived(token));
                                    break;
                                }
                                Err(err) => {
                                    on_event(RemoteAuthEvent::Failed(err));
                                    break;
                                }
                            }
                        }
                    }
                    "finish" => {
                        if let Some(enc) = val.get("encrypted_token").and_then(Value::as_str) {
                            if let Ok(cipher) = B64.decode(enc) {
                                if let Ok(plain) = priv_key.decrypt(Oaep::new::<Sha256>(), &cipher) {
                                    if let Ok(token) = String::from_utf8(plain) {
                                        on_event(RemoteAuthEvent::TokenReceived(token));
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    "cancel" => {
                        on_event(RemoteAuthEvent::Failed(
                            "QR login canceled or expired. Click Refresh QR to try again.".to_string(),
                        ));
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    if let Some(hb) = hb_task {
        hb.abort();
    }
    writer.abort();
}

async fn exchange_remote_auth_ticket(
    ticket: &str,
    priv_key: &RsaPrivateKey,
) -> Result<String, String> {
    let resp = crate::discord::api::client()
        .post("https://discord.com/api/v9/users/@me/remote-auth/login")
        .json(&json!({ "ticket": ticket }))
        .send()
        .await
        .map_err(|e| format!("QR ticket exchange failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("QR ticket HTTP {}", resp.status().as_u16()));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    let enc = val
        .get("encrypted_token")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing encrypted_token in response".to_string())?;
    let cipher = B64.decode(enc).map_err(|e| e.to_string())?;
    let plain = priv_key
        .decrypt(Oaep::new::<Sha256>(), &cipher)
        .map_err(|e| format!("Token decrypt failed: {e}"))?;
    String::from_utf8(plain).map_err(|e| e.to_string())
}
