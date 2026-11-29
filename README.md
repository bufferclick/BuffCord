# BuffCord
LightWeight Discord Alternative. 

## Project Overview
**BuffCord** is an extremely lightweight Discord alternative Windows app made by **Buffer**. It is inspired by Vencord ([GitHub](https://github.com/Vendicated/Vencord)) and aims to solve the high memory usage and lag caused by the official Discord app during gaming.

## Key Features
- **Login**: Login with Discord OAuth.
- **Multiple Accounts**: Switch and add multiple accounts seamlessly.
- **Memory Optimization**: Strips away all useless features to minimize RAM/CPU usage.
- **Game Mode / Tab Switching**: When switching tabs to a different application (like a game), BuffCord strips away EVERYTHING (UI, rendering, etc.) and only plays notifications when someone pings you. Returns to full functionality when switching back.
- **Essential Features Kept**: Emojis, editing profile, and much more.
- **Core Functions**: Video calling and screen sharing still work.
- **Windows Native**: Built for Windows (`.exe` releases, specifically `BC.exe`).

## Tech Stack & Inspiration
- Inspired by [Vencord](https://github.com/Vendicated/Vencord) architecture.
- Built using lightweight Electron/WebView2 or Tauri (TBD) for Windows.
- Uses Supabase for auth/database if needed (connected app).

## Releases
- All updates are shipped as releases `.exe` (specifically `BC.exe`).

## Contributing
- All changes must go through Pull Requests and be merged.
