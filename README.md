# ⚡ BuffCord

**Extremely lightweight Discord alternative for Windows — made by Buffer, written in Rust, inspired by [Vencord](https://github.com/Vendicated/Vencord).**

BuffCord solves the massive RAM, VRAM, and CPU lag caused by running official Electron-based Discord while gaming.

---

## Key Features

- **100% Pure Rust Windows Host (`BC.exe`)**: No Electron, no bundled Node.js, no 150 MB Chromium copy. Ships as a single tiny portable Windows executable (`BC.exe`) built automatically via GitHub Actions Releases.
- **Game Mode Strip / Hibernate (Tab-Out Optimization)**:
  - When you switch away to a game or another app (or minimize BuffCord), BuffCord **destroys the WebView2 browser processes completely** — dropping RAM down to **~6–14 MB** and GPU usage to **0%**.
  - A tiny pure-Rust **Discord Gateway v10 Ping Daemon** stays connected in the background, listening strictly for pings (`@mentions`, DMs, reply pings, role mentions, `@everyone`/`@here`) and alerting you with a crisp built-in Rust PCM audio chime + native Windows Toast notification.
  - Switch back to BuffCord (`Alt+Tab`, taskbar, or system tray) and everything comes right back to the exact channel you were in (or jumps straight to the ping!).
- **Call-Safe Mode — Video Calling & Screen Sharing Still Work**:
  - When you're in a voice channel, video call, or screen share, BuffCord automatically detects active WebRTC connections and enters **Call-Safe Strip Mode** on tab-out — collapsing chat UI rendering & lowering WebView2 memory target without ever dropping your call or stream.
  - Includes Vencord-inspired **WebScreenShareFixes** (lifts bitrate cap, enables stereo stream audio, fixes Discord's `srcObject` thumbnail memory leak).
- **Login with Discord + Multi-Account Switcher**:
  - Log in directly with Discord (email/password, QR code, 2FA, passkeys).
  - Add, switch between, and remove multiple Discord accounts in 1 click from the slim BuffCord top bar or Account Launcher.
  - Every account gets its own isolated WebView2 profile directory and Windows **DPAPI**-encrypted local token storage.
- **Zero Bloat — Essentials Kept (Vencord-Inspired)**:
  - **Removed**: Nitro tabs & upsells, Shop, Quests, Gift Nitro button, App Launcher clutter, Avatar Decorations, Profile Effects overlays, GPU-killing `backdrop-filter` blurs, Discord `/science` & `/metrics` analytics, and Sentry crash telemetry.
  - **Kept**: **Emojis** (picker, custom emojis, reactions, favorites), **Edit Profile** (avatar, banner, display name, bio, pronouns, status), DMs, Servers, Channels, Threads, File Uploads, **Voice**, **Video Calling**, and **Screen Sharing**.
  - **12 Built-in Vencord-Inspired Plugins** toggleable live via `⚙ BuffCord` (`Ctrl+Shift+B`): `UltraLightStrip`, `NoTrack`, `GameModeHibernate`, `WebScreenShareFixes`, `MemorySaver`, `CallTimer`, `ClearURLs`, `FavEmojiFirst`, `NoReplyMention`, `SilentTyping`, `CompactMode`, and `QuickCSS`.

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
| `src/main.rs` | Single-instance Windows app, `tao` window + `tray-icon`, focus/Game Mode state machine, `wry` WebView2 create/destroy lifecycle |
| `src/gateway.rs` | Pure-Rust async Discord Gateway v10 WebSocket ping daemon (~6 MB RAM during Game Mode) |
| `src/accounts.rs` | Multi-account vault & per-account isolated WebView2 profile folders |
| `src/crypto.rs` | Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`) session token encryption |
| `src/memory.rs` | Win32 `K32EmptyWorkingSet`, `K32GetProcessMemoryInfo`, native file/screen dialog guard |
| `src/notify.rs` | Pure-Rust synthesized PCM WAV ping chime (`PlaySoundW`) + Windows Toast (`HKCU` AUMID) |
| `src/plugins.rs` | Vencord-inspired modular plugin registry (12 built-in plugins) |
| `src/ui/inject.js` | Runtime NoTrack, bloat stripper, WebScreenShareFixes, MemorySaver, CallTimer, Top Bar & Settings modal |
| `src/ui/welcome.html` | Native `buffcord://localhost/login` Multi-Account Launcher |

---

Made by **Buffer**. Inspired by [Vendicated/Vencord](https://github.com/Vendicated/Vencord).
