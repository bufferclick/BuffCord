# BuffCord (`BC.exe` & `BC.apk`)

**Made by Buffer** — An ultra-fast, lightweight pure-Rust Discord client for **Windows** and **Android**, inspired by [Vencord](https://github.com/Vendicated/Vencord).

## Downloads

Every release publishes both the Windows portable executable (**`BC.exe`**) and the signed universal Android APK (**`BC.apk`**) on the exact same GitHub Release page:

- **Latest Release (Windows `BC.exe` & Android `BC.apk`)**: [GitHub Releases](https://github.com/bufferclick/BuffCord/releases/latest)

## Key Features

- **Shared Pure-Rust Core (Windows & Android)**:
  - Windows runs a native Rust host (`BC.exe`) paired with Microsoft Edge WebView2 (~1.3 MB portable binary, zero Electron bloat).
  - Android compiles the exact same Rust core into `libbuffcord.so` (`arm64-v8a` + `armeabi-v7a`) over JNI inside a thin zero-Gradle Android shell (`BC.apk`).
- **Native Discord UI (Zero Emojis)**:
  - Preserves Discord's exact native interface, profile cards, Quests, Avatar Decorations, Edit Profile, and emojis without layout shifts.
  - On Android phones, automatically enables a responsive mobile layout with a slide-out server/channel drawer (top-left menu icon or left-edge swipe) and hardware Back button integration.
- **~0.01s Speed Engine (`TurboChannelCache`)**:
  - Prefetches channels on hover / `pointerdown` (Windows) and `touchstart` (Android) and serves stale-while-revalidate channel messages & user profiles in sub-millisecond time across both `fetch` and `XMLHttpRequest`.
- **Instant ~0.01s Game Mode Strip & Resume**:
  - Switching away to a game or another app suspends the WebView (`ICoreWebView2_3::TrySuspend` + process-tree working-set trim on Windows; `WebView.onPause`/`pauseTimers` + `PingDaemonService` on Android) and hands off to BuffCord's pure-Rust async **Discord Gateway v10 Ping Daemon**.
  - Alerts on DMs, @mentions, reply pings, and role mentions using the **default Discord ping sound** (`message1` WAV capture + authentic fallback synthesis) and native OS notifications.
  - Returning restores Discord instantaneously with zero page reload and jumps straight to the pinged channel.
  - **Call-Safe Mode**: Detects active voice, video, and screen-share calls automatically and keeps WebRTC alive in the background without dropping your call.
- **Live Real RAM Readout**:
  - Displays live total memory consumption every 2 seconds (`BC.exe` + all child `msedgewebview2.exe` processes on Windows; real Linux PSS + `/proc/self/status` `VmRSS` on Android).
- **Multi-Account Switcher**:
  - Log in with Discord, add multiple accounts, and switch seamlessly between them on both Windows (isolated DPAPI-encrypted WebView2 profiles) and Android (sandboxed Rust token vault).
- **13 Built-In Vencord-Inspired Plugins**:
  - `TurboChannelCache`, `WebScreenShareFixes`, `NoTrack` (strict telemetry-only blocking — never breaks Quests), `CallTimer`, `MessageLoggerLite`, `NoReplyMention`, `ShowHiddenControls`, `CompactChat`, `HideBlockedMessages`, `QuickCSS`, and more.

## Architecture

```
src/
├── lib.rs          # Shared pure-Rust BuffCord core (cdylib for Android + rlib for Windows)
├── main.rs         # Windows native host (BC.exe: tao + wry WebView2 + Win32)
├── android.rs      # Android JNI bridge (libbuffcord.so: Tokio + rustls Gateway + IPC)
├── accounts.rs     # Multi-account profile & token store
├── config.rs       # Persistent JSON settings & Game Mode config
├── crypto.rs       # DPAPI (Windows) / app-private sandbox token encryption
├── gateway.rs      # Pure-Rust Discord Gateway v10 background ping daemon
├── ipc.rs          # Shared typed JS <-> Rust IPC protocol
├── memory.rs       # Windows process-tree RAM & Android /proc/self/status telemetry
├── notify.rs       # Official Discord message1 WAV cache + fallback synthesis + Win32 Toasts
├── plugins.rs      # Built-in Vencord-inspired plugin catalog
├── icon.rs         # Programmatic vector shield & lightning icon renderer
└── ui/
    ├── mod.rs      # Embedded UI assets & custom protocol handler
    ├── welcome.html# Discord-native multi-account login launcher
    └── inject.js   # TurboChannelCache, Vencord plugins, mobile drawer & native controls

android/
├── AndroidManifest.xml
├── build_apk.sh    # Zero-Gradle pure Android SDK packager (aapt2 + javac + d8 + zipalign + apksigner)
├── res/            # Dark Discord theme & adaptive vector launcher/notification icons
└── src/dev/buffer/buffcord/
    ├── MainActivity.java       # Thin WebView + WebRTC permissions + file picker + Game Mode host
    ├── NativeBridge.java       # JNI declarations, MediaPlayer ping WAV & Notification channels
    └── PingDaemonService.java  # Foreground service for Game Mode Strip & Call-Safe Mode
```

## Building

GitHub Actions automatically tests, lints (`clippy -D warnings`), builds, signs, and publishes both **`BC.exe`** and **`BC.apk`** on every merge to `main`.

- **Windows**: `cargo build --release --bin BC`
- **Android**: Cross-compile `libbuffcord.so` for `aarch64-linux-android` & `armv7-linux-androideabi`, then package with `bash android/build_apk.sh`.
