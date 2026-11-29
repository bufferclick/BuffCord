# BuffCord

**Ultra-fast, lightweight Discord alternative for Windows — made by Buffer, written in Rust, inspired by [Vencord](https://github.com/Vendicated/Vencord).**

BuffCord keeps every single Discord feature intact (including Quests, Profile Cards, Emojis, Edit Profile, Video Calling, and Screen Sharing) while running significantly faster and freeing RAM, CPU, and GPU automatically whenever you switch to a game.

---

## Key Features

- **100% Pure Rust Windows Host (`BC.exe`)**: No Electron, no bundled Node.js, no 150 MB Chromium copy. Ships as a tiny portable standalone executable (`BC.exe`) built automatically via GitHub Actions Releases.
- **Native Discord UI (Zero Emojis)**: Integrates directly into Discord's native top bar and Discord User Settings design language without shifting `#app-mount` or breaking profile cards and popouts.
- **0.01s Instant Game Mode Suspend & Resume**:
  - When you switch to a game or another window, BuffCord pauses media, hides the WebView2 compositor (`0% GPU`), switches WebView2 to `MemoryUsageLevel::Low`, suspends rendering via `ICoreWebView2_3::TrySuspend` (`0% CPU`), trims physical RAM across `BC.exe` and every child WebView2 process via Win32 `K32EmptyWorkingSet`, and runs a tiny pure-Rust **Discord Gateway v10 Ping Daemon**.
  - When someone pings you while stripped, BuffCord plays the **default Discord ping sound** (captured from Discord's official `message1` asset with a pure-Rust Discord-style fallback) and shows a native Windows Toast notification.
  - Switch back to BuffCord and `ICoreWebView2_3::Resume()` brings everything back in **~0.01 seconds** with zero reload (jumping straight to any pinged channel via Discord's in-page router). Optional Deep Destroy mode is also available in Settings.
- **0.01s TurboChannelCache**:
  - Speculatively prefetches channels on hover/pointer-down and serves cached channel messages and user profiles in sub-millisecond time across both `fetch` and `XMLHttpRequest`, with automatic write invalidation.
- **Real Live Total RAM Counter**:
  - Measures true combined memory across `BC.exe` and every child `msedgewebview2.exe` process in BuffCord's process tree and updates live every 2 seconds.
- **Every Discord Feature Preserved**:
  - Keeps Quests, Profile Cards, Avatar Decorations, Profile Effects, Emojis, Edit Profile, DMs, Servers, Threads, Voice, **Video Calling**, and **Screen Sharing** (with Vencord-inspired **WebScreenShareFixes** and **Call-Safe Mode**).
- **Login with Discord + Multi-Account Switcher**:
  - Isolated WebView2 profiles per account with Windows **DPAPI**-encrypted local session tokens and 1-click account switching.
- **13 Built-in Vencord-Inspired Plugins (`Ctrl+Shift+B`)**:
  - `TurboChannelCache`, `NoTrack` (strict telemetry-only, keeps Quests working), `GameModeHibernate`, `WebScreenShareFixes`, `MemorySaver`, `CallTimer`, `ClearURLs`, `FavEmojiFirst`, `HideNitroUpsells` (opt-in), `NoReplyMention`, `SilentTyping`, `CompactMode`, and `QuickCSS`.

---

## Download (`BC.exe`)

Grab the latest compiled **`BC.exe`** directly from [**GitHub Releases**](../../releases/latest).

> **Requirements:** Windows 10 or Windows 11 (uses Windows' built-in Microsoft Edge WebView2 Runtime).

---

## Building from Source (Windows)

```powershell
cargo build --release --bin BC
# Output: target\release\BC.exe
```

Run tests:

```powershell
cargo test
```

---

## Architecture

| Module | Responsibility |
| --- | --- |
| `src/main.rs` | Single-instance Windows app, `tao` window + `tray-icon`, live RAM ticker, Instant Suspend/Resume (`ICoreWebView2_3::TrySuspend` / `Resume`) |
| `src/gateway.rs` | Pure-Rust async Discord Gateway v10 WebSocket ping daemon |
| `src/accounts.rs` | Multi-account vault & per-account isolated WebView2 profile folders |
| `src/crypto.rs` | Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`) session token encryption |
| `src/memory.rs` | Process-tree total RAM measurement (`CreateToolhelp32Snapshot` + `PROCESS_MEMORY_COUNTERS_EX`), full-tree `K32EmptyWorkingSet`, native dialog ownership guard |
| `src/notify.rs` | Cached official default Discord `message1` WAV playback (`PlaySoundW`) + pure-Rust marimba fallback + Windows Toast (`HKCU` AUMID) |
| `src/plugins.rs` | Vencord-inspired modular plugin registry (13 built-in plugins) |
| `src/ui/inject.js` | Native Discord UI controls, Discord-styled Settings modal, TurboChannelCache (hover prefetch + SWR), NoTrack, WebScreenShareFixes, official ping capture |
| `src/ui/welcome.html` | Discord-styled `buffcord://localhost/login` Multi-Account Launcher |

---

Made by **Buffer**. Inspired by [Vendicated/Vencord](https://github.com/Vendicated/Vencord).
