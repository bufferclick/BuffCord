//! Multi-account registry & isolated WebView2 profile manager for BuffCord.
//! Each Discord account receives:
//! - Its own isolated WebView2 user-data directory (`%LOCALAPPDATA%\BuffCord\profiles\<id>\`)
//! - Saved display metadata (username, global_name, Discord user ID, avatar URL)
//! - DPAPI-encrypted Discord session token (used ONLY by the local pure-Rust Gateway
//!   listener for ping notifications while WebView2 is destroyed in Game Mode).

use crate::crypto::{protect_string, unprotect_string};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_DISCORD_URL: &str = "https://discord.com/channels/@me";
pub const DISCORD_LOGIN_URL: &str = "https://discord.com/login";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountEntry {
    /// Local profile slot ID (matches directory name under `profiles/`).
    pub profile_id: String,
    /// Discord snowflake user ID once authenticated.
    pub discord_user_id: Option<String>,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar_hash: Option<String>,
    /// DPAPI-encrypted base64 Discord session token (only for local Rust ping daemon).
    #[serde(default)]
    pub encrypted_token: Option<String>,
    /// Last visited Discord channel URL so restoring from Game Mode returns to the exact spot.
    #[serde(default = "default_url")]
    pub last_url: String,
    pub added_at_epoch: u64,
}

fn default_url() -> String {
    DEFAULT_DISCORD_URL.to_string()
}

/// Safe public view of an account sent to the UI (never exposes tokens).
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicAccountInfo {
    pub profile_id: String,
    pub discord_user_id: Option<String>,
    pub username: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub is_active: bool,
    pub has_ping_daemon_ready: bool,
    pub last_url: String,
}

impl AccountEntry {
    pub fn display_name(&self) -> String {
        self.global_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.username)
            .to_string()
    }

    #[allow(dead_code)]
    pub fn avatar_url(&self) -> Option<String> {
        let uid = self.discord_user_id.as_deref()?;
        let hash = self.avatar_hash.as_deref()?;
        if hash.is_empty() {
            return None;
        }
        // Always request static .webp?size=64 to save RAM/bandwidth!
        Some(format!(
            "https://cdn.discordapp.com/avatars/{uid}/{hash}.webp?size=64"
        ))
    }

    pub fn decrypt_token(&self) -> Option<String> {
        let enc = self.encrypted_token.as_deref()?;
        unprotect_string(enc).ok().filter(|t| !t.is_empty())
    }

    #[allow(dead_code)]
    pub fn to_public(&self, active_profile_id: Option<&str>) -> PublicAccountInfo {
        PublicAccountInfo {
            profile_id: self.profile_id.clone(),
            discord_user_id: self.discord_user_id.clone(),
            username: self.username.clone(),
            display_name: self.display_name(),
            avatar_url: self.avatar_url(),
            is_active: active_profile_id == Some(self.profile_id.as_str()),
            has_ping_daemon_ready: self
                .encrypted_token
                .as_deref()
                .is_some_and(|s| !s.is_empty()),
            last_url: self.last_url.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountStore {
    pub active_profile_id: Option<String>,
    pub accounts: Vec<AccountEntry>,
}

pub struct AuthenticatedAccount {
    pub discord_user_id: String,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar_hash: Option<String>,
    pub token: Option<String>,
}

impl AccountStore {
    pub fn load_from(dir: &Path) -> Self {
        let path = dir.join("accounts.json");
        fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<AccountStore>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| format!("Create accounts dir failed: {e}"))?;
        let path = dir.join("accounts.json");
        let json =
            serde_json::to_string_pretty(self).map_err(|e| format!("Serialize accounts: {e}"))?;
        fs::write(&path, json).map_err(|e| format!("Write accounts failed: {e}"))
    }

    /// Generate a fresh profile slot ID for adding a new Discord account.
    pub fn create_pending_profile(&mut self) -> AccountEntry {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let profile_id = format!("acc_{now:x}_{}", self.accounts.len() + 1);
        let entry = AccountEntry {
            profile_id: profile_id.clone(),
            discord_user_id: None,
            username: "Signing in...".to_string(),
            global_name: None,
            avatar_hash: None,
            encrypted_token: None,
            last_url: DISCORD_LOGIN_URL.to_string(),
            added_at_epoch: (now / 1000) as u64,
        };
        self.accounts.push(entry.clone());
        self.active_profile_id = Some(profile_id);
        entry
    }

    /// Update an active profile slot once Discord authentication completes.
    /// Deduplicates if the user logged into an already-saved Discord account.
    pub fn record_authenticated_account(
        &mut self,
        profile_id: &str,
        info: AuthenticatedAccount,
    ) -> bool {
        let AuthenticatedAccount {
            discord_user_id,
            username,
            global_name,
            avatar_hash,
            token,
        } = info;
        let encrypted_token = token
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .and_then(|t| protect_string(t.trim()).ok());

        // Check if another profile already owns this Discord user ID
        if let Some(existing_idx) = self.accounts.iter().position(|a| {
            a.discord_user_id.as_deref() == Some(discord_user_id.as_str())
                && a.profile_id != profile_id
        }) {
            // Update the existing entry and remove the redundant pending slot
            let existing_id = self.accounts[existing_idx].profile_id.clone();
            let entry = &mut self.accounts[existing_idx];
            entry.username = username;
            entry.global_name = global_name;
            entry.avatar_hash = avatar_hash;
            if let Some(enc) = encrypted_token {
                entry.encrypted_token = Some(enc);
            }
            if entry.last_url == DISCORD_LOGIN_URL {
                entry.last_url = DEFAULT_DISCORD_URL.to_string();
            }
            // Keep the currently live profile directory by swapping IDs if needed,
            // or simply retain current profile_id and retire the older duplicate.
            let old_profile_id = existing_id;
            self.accounts[existing_idx].profile_id = profile_id.to_string();
            self.accounts.retain(|a| {
                a.profile_id == profile_id
                    || a.discord_user_id.as_deref() != Some(discord_user_id.as_str())
            });
            // If we somehow left two with same profile_id, keep the first (updated) one
            let mut seen = false;
            self.accounts.retain(|a| {
                if a.profile_id == profile_id {
                    if seen {
                        return false;
                    }
                    seen = true;
                }
                a.profile_id != old_profile_id
            });
            self.active_profile_id = Some(profile_id.to_string());
            return true;
        }

        if let Some(entry) = self
            .accounts
            .iter_mut()
            .find(|a| a.profile_id == profile_id)
        {
            let changed = entry.discord_user_id.as_deref() != Some(discord_user_id.as_str())
                || entry.username != username
                || entry.global_name != global_name
                || entry.avatar_hash != avatar_hash
                || (encrypted_token.is_some() && entry.encrypted_token != encrypted_token);

            entry.discord_user_id = Some(discord_user_id);
            entry.username = username;
            entry.global_name = global_name;
            entry.avatar_hash = avatar_hash;
            if let Some(enc) = encrypted_token {
                entry.encrypted_token = Some(enc);
            }
            if entry.last_url == DISCORD_LOGIN_URL {
                entry.last_url = DEFAULT_DISCORD_URL.to_string();
            }
            return changed;
        }

        false
    }

    /// Update only the encrypted session token for the active profile.
    #[allow(dead_code)]
    pub fn update_token(&mut self, profile_id: &str, token: &str) -> bool {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Ok(enc) = protect_string(trimmed) else {
            return false;
        };
        let Some(entry) = self
            .accounts
            .iter_mut()
            .find(|a| a.profile_id == profile_id)
        else {
            return false;
        };
        if entry.encrypted_token.as_deref() != Some(enc.as_str()) {
            entry.encrypted_token = Some(enc);
            return true;
        }
        false
    }

    #[allow(dead_code)]
    pub fn update_last_url(&mut self, profile_id: &str, url: &str) {
        if !url.starts_with("https://discord.com/") {
            return;
        }
        if let Some(entry) = self
            .accounts
            .iter_mut()
            .find(|a| a.profile_id == profile_id)
        {
            entry.last_url = url.to_string();
        }
    }

    /// Remove unfinished "Signing in..." slots that never completed authentication.
    pub fn prune_unauthenticated(&mut self, base_dir: &Path, keep_profile_id: Option<&str>) {
        let mut to_delete = Vec::new();
        self.accounts.retain(|a| {
            let keep = a.discord_user_id.is_some()
                || keep_profile_id == Some(a.profile_id.as_str());
            if !keep {
                to_delete.push(a.profile_id.clone());
            }
            keep
        });
        for pid in to_delete {
            let _ = fs::remove_dir_all(profile_webview_dir(base_dir, &pid));
        }
    }

    pub fn active_account(&self) -> Option<&AccountEntry> {
        let active_id = self.active_profile_id.as_deref()?;
        self.accounts.iter().find(|a| a.profile_id == active_id)
    }

    pub fn switch_to(&mut self, profile_id: &str) -> Option<&AccountEntry> {
        if self.accounts.iter().any(|a| a.profile_id == profile_id) {
            self.active_profile_id = Some(profile_id.to_string());
            return self.active_account();
        }
        None
    }

    pub fn remove_account(&mut self, base_dir: &Path, profile_id: &str) -> bool {
        let before = self.accounts.len();
        self.accounts.retain(|a| a.profile_id != profile_id);
        let removed = self.accounts.len() != before;
        if removed {
            if self.active_profile_id.as_deref() == Some(profile_id) {
                self.active_profile_id = self.accounts.first().map(|a| a.profile_id.clone());
            }
            let _ = fs::remove_dir_all(profile_webview_dir(base_dir, profile_id));
        }
        removed
    }

    #[allow(dead_code)]
    pub fn public_list(&self) -> Vec<PublicAccountInfo> {
        self.accounts
            .iter()
            .filter(|a| a.discord_user_id.is_some())
            .map(|a| a.to_public(self.active_profile_id.as_deref()))
            .collect()
    }
}

/// Isolated WebView2 user-data directory for a given account profile.
pub fn profile_webview_dir(base_dir: &Path, profile_id: &str) -> PathBuf {
    base_dir.join("profiles").join(profile_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_account_lifecycle() {
        let tmp = std::env::temp_dir().join("buffcord_acc_test");
        let _ = fs::remove_dir_all(&tmp);

        let mut store = AccountStore::default();
        let p1 = store.create_pending_profile();
        assert!(store.record_authenticated_account(
            &p1.profile_id,
            AuthenticatedAccount {
                discord_user_id: "100001".to_string(),
                username: "buffer_main".to_string(),
                global_name: Some("Buffer".to_string()),
                avatar_hash: Some("abc123".to_string()),
                token: Some("secret_token_one".to_string()),
            },
        ));

        let p2 = store.create_pending_profile();
        assert!(store.record_authenticated_account(
            &p2.profile_id,
            AuthenticatedAccount {
                discord_user_id: "200002".to_string(),
                username: "buffer_alt".to_string(),
                global_name: None,
                avatar_hash: None,
                token: Some("secret_token_two".to_string()),
            },
        ));

        assert_eq!(store.public_list().len(), 2);
        store.switch_to(&p1.profile_id).unwrap();
        assert_eq!(
            store.active_account().unwrap().decrypt_token().as_deref(),
            Some("secret_token_one")
        );

        store.save_to(&tmp).unwrap();
        let reloaded = AccountStore::load_from(&tmp);
        assert_eq!(reloaded.accounts.len(), 2);
        assert_eq!(
            reloaded.active_account().unwrap().username,
            "buffer_main"
        );

        let mut reloaded = reloaded;
        assert!(reloaded.remove_account(&tmp, &p1.profile_id));
        assert_eq!(reloaded.accounts.len(), 1);
        assert_eq!(
            reloaded.active_account().unwrap().username,
            "buffer_alt"
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}
