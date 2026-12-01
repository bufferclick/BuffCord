# BuffCord (`BC.exe`)

> **Ultra-low-RAM pure-Rust native Windows Discord client made by Buffer — inspired by [Vencord](https://github.com/Vendicated/Vencord).**

BuffCord **v3.3.1** completely replaces Electron and always-on Chromium WebView2 with a **100% pure-Rust native Discord client** (`tao` + `egui` + zero-GPU-driver Win32 GDI software rasterizer + native Rust Discord Gateway v9 & REST v9) — running at **~17–22 MB RAM**!

---

## Why BuffCord v3.3.1?

| Metric | Official Discord (Electron) | WebView2 Wrappers | **BuffCord v3.3.1 (`BC.exe`)** |
|---|---|---|---|
| **Active RAM Usage** | ~350–650 MB | ~250–400 MB | **~17–22 MB** (single process!) |
| **Game Mode / Background RAM** | ~300–500 MB | ~100–200 MB | **~5–10 MB** (0% CPU / 0% GPU) |
| **Cold Startup Speed** | 3–8 seconds | 2–5 seconds | **<50 ms** (instant disk-cached open!) |
| **Server Folders & Order** | Native | Native | **Exact Discord Server Folders & Order** |
| **Embeds & Components V2** | Native | Native | **Native Rich Embeds & Components V2** |
| **Profile Cards** | Native | Often clipped/blank | **100% Native Rust Profile Cards** |
| **QuickCSS Custom Themes** | Requires mod | Heavy CSS reflow | **Live Pure-Rust QuickCSS Engine** |

---

## Key Features

- **~17–22 MB Active RAM & ~5–10 MB Game Mode**: Zero Electron, zero always-on Chromium processes, and zero DX11/Vulkan GPU driver DLL memory overhead. When you switch to a game, BuffCord releases its backbuffer and trims working-set memory to ~5–10 MB (0% CPU/GPU) while staying connected to Discord via its native Rust Gateway client.
- **Exact Discord Server Order & Collapsible Server Folders**: Automatically decodes your Discord `PreloadedUserSettings` server order & folders (both from Gateway `READY` and REST) and persists them locally, rendering collapsed 2×2 mini-grid folder icons and smooth color-tinted expanded folders.
- **Rich Embeds & Discord Components V2**: Full native rendering for Rich Embeds (thumbnails, full-width images, inline multi-column fields, author/footer icons, markdown) AND Discord **Components V2** (Containers with accent stripes & spoilers, Sections with Thumbnail/Button accessories, Text Displays with headings/subtext/masked links, Media Galleries, Files, Separators, Action Rows, Buttons, and Select Menus).
- **1-Key Factory Reset (`Ctrl + Alt + Shift + F`)**: Press **`Ctrl + Alt + Shift + F`** anywhere inside BuffCord (or hold **`Ctrl + Shift + Alt`** and click **Add Account**) to completely wipe all saved accounts, tokens, QuickCSS, settings, profiles, and disk cache back to a clean first-run state.
- **Unicode & Custom Discord Emoji**: Windows Segoe UI Emoji/Symbol fallback fonts render emoji in channel names and messages; custom static and animated emoji load from Discord CDN (animated GIFs show a native preview frame). A compact composer emoji picker inserts common emoji, while reactions remain clickable.
- **Message Actions & Quick Reply**: Hover toolbars keep their hit area while moving the pointer from a message to the controls; larger actions include Reply, Copy, Edit, and Delete. Hover a message and press **R** to reply.
- **Non-Blank Native Profile Cards**: Click any avatar, username, `@mention`, or member list row to view full Discord Profile Cards (custom banner or accent color, avatar + status dot, badges, custom status, About Me bio, Discord & Server join dates, colored server roles, mutuals, and 1-click Message / Copy ID). Cards are height-bounded and retain cached user details when profile enrichment is unavailable.
- **Image Lightbox & Safe Browser Launch**: Click chat image attachments or embed thumbnails for an in-app full-size preview, then choose **Open Original in Browser**. Browser launch and native file dialogs run away from the UI event loop to avoid re-entrant Windows crashes.
- **Stable Friends & Server Rails**: Separate server-icon texture caching from avatars and avoid fetching images for off-screen Friends, DM, and server rows, preventing large account lists from cycling through endless reloads.
- **Centered Monochrome Login**: A viewport-centered pure black, white, and gray login experience, with no theme accent colors bleeding into the auth screen.
- **YouTube & Video Attachments**: Discord video unfurls show their native thumbnail/title preview with a Watch on YouTube button; MP4/WebM attachments expose a Watch video action. GIFs and images preview in the in-app lightbox with an Open Original option for full browser playback.
- **Live QuickCSS Theme Engine**: Paste standard Discord/Vencord `:root` CSS variables (`--background-primary`, `--background-secondary`, `--background-tertiary`, `--brand-experiment`, `--text-normal`, `--radius`) and selectors (`.guilds`, `.sidebar`, `.chat`, `.composer`, `.profile-card`) in **BuffCord Settings -> QuickCSS** and watch your theme update live. Includes built-in **Midnight Obsidian** and **Pure OLED Black** presets.
- **Official Discord QR Code, Email/Password (+ 2FA), & Token Login**: Scan the live QR code with your Discord mobile app for instant zero-captcha login, or sign in with Email/Password, Token, or the on-demand Browser Captcha popup.
- **Multi-Account Switcher (DPAPI Vault)**: Save and switch between multiple Discord accounts in under a second. Tokens are encrypted at rest with Windows DPAPI (`CryptProtectData`).
- **On-Demand Voice / Video / Screen Share (`WebScreenShareFixes`)**: Normal browsing spawns **zero** browser processes. Clicking a Voice channel or the Video Call button opens an isolated on-demand Call Window with Vencord-inspired `WebScreenShareFixes` (80 Mbps stream bitrate, Opus stereo audio, `srcObject` leak fix). Closing the Call Window destroys the WebView2 process completely so RAM drops straight back under 40 MB.
- **Vencord-Inspired Pure-Rust Plugins**: `TurboChannelCache`, `NoTrack`, `GameModeStrip`, `WebScreenShareFixes`, `MessageLogger`, `ClearURLs`, `UltraLowMemory`, `CallTimer`, `HideBlockedMessages`, `NoReplyMention`, `SilentTyping`, `CompactMode`, and `QuickCSS`.
- **Discord Quests, Friends, Pins, Search & Edit Profile**: Built natively into BuffCord.
- **Authentic Discord Ping Alerts**: Downloads and caches Discord's official default `message1` notification audio, decodes it in pure Rust to native Win32 PCM playback, and combines it with Windows 10/11 Toast notifications + taskbar flash on DMs, `@mentions`, replies, and optional `@everyone/@here`.

---

## Download & Run (Windows 10/11 x64)

1. Download **`BC.exe`** from [GitHub Releases](https://github.com/bufferclick/BuffCord/releases/latest).
2. Double-click **`BC.exe`** (standalone portable executable — no installer required!).
3. Scan the QR code with your Discord mobile app (or sign in via Email/Password or Token).
4. Press **`Ctrl + Shift + B`** (or click the top-right gear icon) to open **BuffCord Settings** for Plugins, Game Mode, Accounts, QuickCSS, and Edit Profile.

---

## Building from Source (Windows)

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
# Output: target\release\BC.exe
```

---

## Credits

- **Made by Buffer** (`bufferclick/BuffCord`)
- Inspired by **[Vendicated/Vencord](https://github.com/Vendicated/Vencord)**
