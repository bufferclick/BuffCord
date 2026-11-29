//! Shared pure-Rust core for BuffCord (Windows `BC.exe` & Android `BC.apk`).
//! Made by Buffer — inspired by Vencord (https://github.com/Vendicated/Vencord).

pub mod accounts;
pub mod config;
pub mod crypto;
pub mod gateway;
pub mod icon;
pub mod ipc;
pub mod memory;
pub mod notify;
pub mod plugins;
pub mod ui;

#[cfg(target_os = "android")]
pub mod android;
