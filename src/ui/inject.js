/*
 * BuffCord Runtime Engine — Made by Buffer
 * Vencord-inspired lightweight Discord patcher, telemetry blocker, bloat stripper,
 * multi-account switcher bar, Call-Safe Game Mode, and WebScreenShareFixes.
 */
(function () {
  "use strict";
  if (window.__BUFFCORD_INITIALIZED__) return;
  window.__BUFFCORD_INITIALIZED__ = true;

  // Only inject full Discord patches on discord.com (not buffcord:// launcher)
  const isDiscordHost =
    typeof location !== "undefined" &&
    /(^|\.)discord\.com$/i.test(location.hostname || "");
  if (!isDiscordHost) return;

  // ---------------------------------------------------------------------------
  // IPC Helper
  // ---------------------------------------------------------------------------
  function sendIpc(payload) {
    try {
      if (window.ipc && typeof window.ipc.postMessage === "function") {
        window.ipc.postMessage(JSON.stringify(payload));
      }
    } catch (_) {}
  }

  let state = {
    version: "2.0.0",
    active_profile_id: null,
    accounts: [],
    config: {
      game_mode: {
        auto_hibernate: true,
        hibernate_delay_ms: 1500,
        close_to_tray: true,
        play_ping_sound: true,
        show_toast_notifications: true,
        alert_on_everyone: true,
        flash_taskbar_on_ping: true,
      },
      plugins: {
        ultra_light_strip: true,
        no_track: true,
        game_mode_hibernate: true,
        web_screen_share_fixes: true,
        memory_saver: true,
        call_timer: true,
        clear_urls: true,
        fav_emoji_first: true,
        no_reply_mention: false,
        silent_typing: false,
        compact_mode: false,
        quick_css: true,
      },
      quick_css: "",
    },
    plugin_catalog: [],
    ram_mb: 0,
    in_call: false,
    auto_hibernate_active: true,
  };

  function isPluginOn(id) {
    return !!(state.config && state.config.plugins && state.config.plugins[id]);
  }

  // ---------------------------------------------------------------------------
  // 1. NoTrack (Vencord-inspired): Disable Sentry + Block /science & /metrics
  // ---------------------------------------------------------------------------
  try {
    Object.defineProperty(window, "DiscordSentry", {
      configurable: true,
      get: function () {
        return undefined;
      },
      set: function () {},
    });
  } catch (_) {}

  const BLOCKED_TELEMETRY_RE =
    /\/api\/v\d+\/(science|metrics|track|quests|collectibles-marketing|promotions)|sentry\.io|google-analytics\.com|googletagmanager\.com/i;
  const TYPING_RE = /\/api\/v\d+\/channels\/\d+\/typing$/i;
  const USERS_ME_RE = /\/api\/v\d+\/users\/@me(\?|$)/i;

  let capturedToken = null;
  let capturedUserId = null;

  function reportToken(rawToken) {
    if (!rawToken || typeof rawToken !== "string") return;
    const clean = rawToken.replace(/^"|"$/g, "").trim();
    if (!clean || clean === "undefined" || clean === "null" || clean.length < 20) return;
    if (clean === capturedToken) return;
    capturedToken = clean;
    sendIpc({ type: "token_captured", token: clean });
    // Fetch /users/@me once if we haven't detected profile metadata yet
    if (!capturedUserId) {
      try {
        origFetch("https://discord.com/api/v9/users/@me", {
          headers: { Authorization: clean },
        })
          .then((r) => (r.ok ? r.json() : null))
          .then((u) => reportUserObj(u))
          .catch(() => {});
      } catch (_) {}
    }
  }

  function reportUserObj(user) {
    if (!user || !user.id || !user.username) return;
    if (capturedUserId === user.id && capturedToken) {
      // Still sync in case username/avatar changed during Edit Profile!
    }
    capturedUserId = String(user.id);
    sendIpc({
      type: "account_detected",
      user_id: String(user.id),
      username: String(user.username),
      global_name: user.global_name ? String(user.global_name) : null,
      avatar: user.avatar ? String(user.avatar) : null,
      token: capturedToken,
    });
  }

  // Wrap fetch BEFORE Discord loads
  const origFetch = window.fetch.bind(window);
  window.fetch = function (input, init) {
    try {
      const url = typeof input === "string" ? input : input && input.url ? input.url : "";
      const method = ((init && init.method) || "GET").toUpperCase();

      // Inspect Authorization header on discord API calls for local Game Mode Ping Daemon
      if (/discord\.com\/api\//i.test(url) && init && init.headers) {
        let auth = null;
        if (init.headers instanceof Headers) {
          auth = init.headers.get("Authorization") || init.headers.get("authorization");
        } else if (typeof init.headers === "object") {
          auth = init.headers.Authorization || init.headers.authorization;
        }
        if (auth) reportToken(auth);
      }

      if (isPluginOn("no_track") && BLOCKED_TELEMETRY_RE.test(url)) {
        return Promise.resolve(new Response(null, { status: 204 }));
      }
      if (isPluginOn("silent_typing") && method === "POST" && TYPING_RE.test(url)) {
        return Promise.resolve(new Response(null, { status: 204 }));
      }

      const promise = origFetch(input, init);
      if (USERS_ME_RE.test(url) && (method === "GET" || method === "PATCH")) {
        promise
          .then((res) => {
            if (res && res.ok) {
              res
                .clone()
                .json()
                .then((u) => reportUserObj(u))
                .catch(() => {});
            }
          })
          .catch(() => {});
      }
      return promise;
    } catch (_) {
      return origFetch(input, init);
    }
  };

  // Wrap XMLHttpRequest BEFORE Discord loads
  const origXhrOpen = XMLHttpRequest.prototype.open;
  const origXhrSend = XMLHttpRequest.prototype.send;
  const origXhrSetHeader = XMLHttpRequest.prototype.setRequestHeader;

  XMLHttpRequest.prototype.open = function (method, url) {
    this.__bc_url = typeof url === "string" ? url : String(url || "");
    this.__bc_method = String(method || "GET").toUpperCase();
    this.__bc_blocked =
      (isPluginOn("no_track") && BLOCKED_TELEMETRY_RE.test(this.__bc_url)) ||
      (isPluginOn("silent_typing") &&
        this.__bc_method === "POST" &&
        TYPING_RE.test(this.__bc_url));
    if (this.__bc_blocked) return;
    return origXhrOpen.apply(this, arguments);
  };

  XMLHttpRequest.prototype.setRequestHeader = function (name, value) {
    if (this.__bc_blocked) return;
    if (
      String(name).toLowerCase() === "authorization" &&
      /discord\.com\/api\//i.test(this.__bc_url || "")
    ) {
      reportToken(value);
    }
    return origXhrSetHeader.apply(this, arguments);
  };

  XMLHttpRequest.prototype.send = function () {
    if (this.__bc_blocked) {
      try {
        Object.defineProperty(this, "status", { value: 204 });
        Object.defineProperty(this, "readyState", { value: 4 });
        if (typeof this.onload === "function") this.onload();
      } catch (_) {}
      return;
    }
    if (
      USERS_ME_RE.test(this.__bc_url || "") &&
      (this.__bc_method === "GET" || this.__bc_method === "PATCH")
    ) {
      this.addEventListener("load", function () {
        try {
          if (this.status >= 200 && this.status < 300 && this.responseText) {
            reportUserObj(JSON.parse(this.responseText));
          }
        } catch (_) {}
      });
    }
    return origXhrSend.apply(this, arguments);
  };

  if (navigator.sendBeacon) {
    const origBeacon = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = function (url, data) {
      if (isPluginOn("no_track") && BLOCKED_TELEMETRY_RE.test(String(url || ""))) {
        return true;
      }
      return origBeacon(url, data);
    };
  }

  // ---------------------------------------------------------------------------
  // 2. WebScreenShareFixes (inspired by Vencord's webScreenShareFixes.web)
  //    + Accurate Voice/Video/ScreenShare Call Detection for Call-Safe Mode!
  // ---------------------------------------------------------------------------
  const activePeerConnections = new Set();
  let lastReportedInCall = false;

  function syncCallState() {
    let livePc = false;
    activePeerConnections.forEach((pc) => {
      const s = pc.connectionState || pc.iceConnectionState;
      if (s === "connected" || s === "connecting" || s === "checking" || s === "new") {
        livePc = true;
      } else if (s === "closed" || s === "failed" || s === "disconnected") {
        activePeerConnections.delete(pc);
      }
    });
    const domInCall = !!document.querySelector(
      '[class*="rtcConnectionStatus"], button[aria-label="Disconnect"]'
    );
    const inCall = livePc || domInCall;
    if (inCall !== lastReportedInCall) {
      lastReportedInCall = inCall;
      sendIpc({ type: "call_state_changed", in_call: inCall });
      updateBarCallBadge(inCall);
    }
  }

  function addFmtpParams(sdp, codecRegex, params) {
    const lines = sdp.split(/\r?\n/);
    const payloads = new Set();
    for (const line of lines) {
      const m = line.match(/^a=rtpmap:(\d+) ([^/]+)\//);
      if (m && codecRegex.test(m[2])) payloads.add(m[1]);
    }
    return lines
      .map((line) => {
        const m = line.match(/^a=fmtp:(\d+) (.*)$/);
        if (!m || !payloads.has(m[1])) return line;
        const cfg = m[2].split(";").filter(Boolean);
        const keys = new Set(cfg.map((e) => e.split("=")[0]));
        for (const [k, v] of Object.entries(params)) {
          if (!keys.has(k)) cfg.push(k + "=" + v);
        }
        return "a=fmtp:" + m[1] + " " + cfg.join(";");
      })
      .join("\r\n");
  }

  if (typeof window.RTCPeerConnection === "function") {
    const OrigRTCPC = window.RTCPeerConnection;
    window.RTCPeerConnection = function (...args) {
      const pc = new OrigRTCPC(...args);
      activePeerConnections.add(pc);
      const onChange = () => syncCallState();
      pc.addEventListener("connectionstatechange", onChange);
      pc.addEventListener("iceconnectionstatechange", onChange);
      const origClose = pc.close.bind(pc);
      pc.close = function () {
        activePeerConnections.delete(pc);
        syncCallState();
        return origClose();
      };

      // Vencord WebScreenShareFixes: unlock bitrate & stereo stream audio in SDP
      const origSetRemote = pc.setRemoteDescription.bind(pc);
      pc.setRemoteDescription = function (desc) {
        try {
          if (isPluginOn("web_screen_share_fixes") && desc && desc.sdp) {
            let sdp = desc.sdp;
            // Lift Chromium's low 2500kbps video cap & boost start bitrate
            sdp = sdp.replace(/x-google-max-bitrate=\d+/g, "x-google-max-bitrate=80000");
            sdp = addFmtpParams(sdp, /^(H264|H265|VP8|VP9|AV1)$/i, {
              "x-google-start-bitrate": "2500",
            });
            // Enable stereo Opus when video/screen stream is present
            if (/^m=video /m.test(sdp)) {
              sdp = addFmtpParams(sdp, /^opus$/i, {
                stereo: "1",
                "sprop-stereo": "1",
              });
            }
            desc = new RTCSessionDescription({ type: desc.type, sdp });
          }
        } catch (_) {}
        return origSetRemote(desc);
      };

      syncCallState();
      return pc;
    };
    window.RTCPeerConnection.prototype = OrigRTCPC.prototype;
    Object.setPrototypeOf(window.RTCPeerConnection, OrigRTCPC);
  }

  // Vencord WebScreenShareFixes: fix Discord's stream thumbnail srcObject memory leak!
  try {
    const origRemoveAttr = HTMLMediaElement.prototype.removeAttribute;
    HTMLMediaElement.prototype.removeAttribute = function (name) {
      if (isPluginOn("web_screen_share_fixes") && name === "srcObject") {
        try {
          this.pause();
          this.srcObject = null;
        } catch (_) {}
        return;
      }
      return origRemoveAttr.apply(this, arguments);
    };
  } catch (_) {}

  // Dialog guard when opening screen share picker or camera/mic prompt or file picker
  if (navigator.mediaDevices) {
    if (typeof navigator.mediaDevices.getDisplayMedia === "function") {
      const origGdm = navigator.mediaDevices.getDisplayMedia.bind(navigator.mediaDevices);
      navigator.mediaDevices.getDisplayMedia = function () {
        sendIpc({ type: "dialog_guard", active: true });
        return origGdm.apply(this, arguments).finally(() => {
          setTimeout(() => sendIpc({ type: "dialog_guard", active: false }), 1200);
          syncCallState();
        });
      };
    }
    if (typeof navigator.mediaDevices.getUserMedia === "function") {
      const origGum = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
      navigator.mediaDevices.getUserMedia = function () {
        sendIpc({ type: "dialog_guard", active: true });
        return origGum.apply(this, arguments).finally(() => {
          setTimeout(() => sendIpc({ type: "dialog_guard", active: false }), 1000);
          syncCallState();
        });
      };
    }
  }

  document.addEventListener(
    "click",
    (e) => {
      const t = e.target;
      if (t && t.tagName === "INPUT" && t.type === "file") {
        sendIpc({ type: "dialog_guard", active: true });
        setTimeout(() => sendIpc({ type: "dialog_guard", active: false }), 8000);
      }
    },
    true
  );

  // ---------------------------------------------------------------------------
  // 3. ClearURLs (Vencord-inspired): strip tracking params on clicks & pastes
  // ---------------------------------------------------------------------------
  const TRACKING_PARAMS = new Set([
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
    "utm_id",
    "fbclid",
    "gclid",
    "dclid",
    "si",
    "igsh",
    "igshid",
    "mc_cid",
    "mc_eid",
    "ref_src",
    "ref_url",
    "feature",
  ]);

  function cleanUrlString(raw) {
    try {
      const u = new URL(raw);
      let changed = false;
      for (const key of [...u.searchParams.keys()]) {
        if (TRACKING_PARAMS.has(key.toLowerCase()) || key.toLowerCase().startsWith("utm_")) {
          u.searchParams.delete(key);
          changed = true;
        }
      }
      return changed ? u.toString() : raw;
    } catch (_) {
      return raw;
    }
  }

  document.addEventListener(
    "click",
    (e) => {
      if (!isPluginOn("clear_urls")) return;
      const anchor = e.target && e.target.closest ? e.target.closest("a[href]") : null;
      if (anchor && /^https?:\/\//i.test(anchor.href)) {
        const cleaned = cleanUrlString(anchor.href);
        if (cleaned !== anchor.href) anchor.href = cleaned;
      }
    },
    true
  );

  // ---------------------------------------------------------------------------
  // 4. UltraLightStrip + MemorySaver + CompactMode + Call-Safe Strip CSS
  // ---------------------------------------------------------------------------
  const TOPBAR_HEIGHT = 32;

  const BASE_CSS = `
    /* Reserve sleek 32px top bar for BuffCord chrome */
    #app-mount {
      top: ${TOPBAR_HEIGHT}px !important;
      height: calc(100vh - ${TOPBAR_HEIGHT}px) !important;
      position: fixed !important;
      left: 0 !important;
      right: 0 !important;
    }

    #buffcord-topbar {
      position: fixed;
      top: 0; left: 0; right: 0;
      height: ${TOPBAR_HEIGHT}px;
      background: #111214;
      border-bottom: 1px solid #23252a;
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 0 10px;
      z-index: 2147483000;
      font-family: "Segoe UI", system-ui, sans-serif;
      font-size: 12px;
      color: #e3e5e8;
      user-select: none;
    }
    #buffcord-topbar .bc-group {
      display: flex;
      align-items: center;
      gap: 8px;
      min-width: 0;
    }
    #buffcord-topbar .bc-brand {
      display: flex;
      align-items: center;
      gap: 6px;
      font-weight: 800;
      letter-spacing: -0.01em;
      color: #fff;
    }
    #buffcord-topbar .bc-bolt {
      width: 18px;
      height: 18px;
      border-radius: 5px;
      background: linear-gradient(135deg, #5865f2, #38bdf8);
      display: inline-grid;
      place-items: center;
      font-size: 11px;
    }
    #buffcord-topbar .bc-by {
      color: #80848e;
      font-weight: 500;
      font-size: 11px;
    }
    #buffcord-topbar .bc-pill {
      background: #1e1f22;
      border: 1px solid #2e3035;
      border-radius: 6px;
      padding: 2px 8px;
      font-size: 11px;
      color: #b5bac1;
      display: inline-flex;
      align-items: center;
      gap: 5px;
    }
    #buffcord-topbar .bc-pill.call {
      background: rgba(35, 165, 90, 0.16);
      border-color: rgba(35, 165, 90, 0.45);
      color: #4ade80;
      font-weight: 700;
    }
    #buffcord-topbar .bc-btn {
      background: #1e1f22;
      border: 1px solid #2e3035;
      border-radius: 6px;
      color: #dbdee1;
      padding: 3px 9px;
      font-size: 11px;
      font-weight: 600;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      gap: 5px;
    }
    #buffcord-topbar .bc-btn:hover {
      background: #2b2d31;
      border-color: #5865f2;
      color: #fff;
    }
    #buffcord-topbar .bc-btn.accent {
      background: #5865f2;
      border-color: #5865f2;
      color: #fff;
    }
    #buffcord-topbar .bc-btn.accent:hover {
      background: #4752c4;
    }
    #buffcord-topbar .bc-acc-avatar {
      width: 16px;
      height: 16px;
      border-radius: 50%;
      object-fit: cover;
      background: #5865f2;
      display: inline-grid;
      place-items: center;
      font-size: 9px;
      font-weight: 800;
      color: #fff;
    }

    /* Account Switcher Dropdown */
    #buffcord-acc-menu {
      position: fixed;
      top: ${TOPBAR_HEIGHT + 4}px;
      left: 160px;
      width: 270px;
      background: #181a1f;
      border: 1px solid #2e323d;
      border-radius: 10px;
      padding: 8px;
      box-shadow: 0 14px 36px rgba(0, 0, 0, 0.6);
      z-index: 2147483100;
      font-family: "Segoe UI", system-ui, sans-serif;
      color: #f2f4f8;
      display: none;
    }
    #buffcord-acc-menu.open { display: block; }
    #buffcord-acc-menu .bc-menu-head {
      font-size: 10px;
      text-transform: uppercase;
      letter-spacing: 0.08em;
      color: #949ba4;
      padding: 4px 6px 6px;
      font-weight: 700;
    }
    #buffcord-acc-menu .bc-acc-row {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 7px 8px;
      border-radius: 7px;
      cursor: pointer;
      gap: 8px;
    }
    #buffcord-acc-menu .bc-acc-row:hover { background: #262933; }
    #buffcord-acc-menu .bc-acc-row.active { background: rgba(88, 101, 242, 0.18); }
    #buffcord-acc-menu .bc-acc-info {
      display: flex;
      align-items: center;
      gap: 8px;
      min-width: 0;
      flex: 1;
    }
    #buffcord-acc-menu .bc-acc-info img,
    #buffcord-acc-menu .bc-acc-info .bc-init {
      width: 26px;
      height: 26px;
      border-radius: 50%;
      flex-shrink: 0;
      object-fit: cover;
      background: #5865f2;
      display: grid;
      place-items: center;
      font-weight: 700;
      font-size: 12px;
    }
    #buffcord-acc-menu .bc-acc-names { min-width: 0; }
    #buffcord-acc-menu .bc-acc-dn {
      font-size: 12px; font-weight: 700;
      white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
    }
    #buffcord-acc-menu .bc-acc-un { font-size: 11px; color: #949ba4; }
    #buffcord-acc-menu .bc-del {
      background: transparent;
      border: none;
      color: #80848e;
      cursor: pointer;
      padding: 2px 5px;
      border-radius: 4px;
      font-size: 12px;
    }
    #buffcord-acc-menu .bc-del:hover { color: #f23f42; background: rgba(242, 63, 66, 0.14); }
    #buffcord-acc-menu .bc-sep {
      height: 1px; background: #2b2f3a; margin: 6px 0;
    }
    #buffcord-acc-menu .bc-menu-action {
      width: 100%;
      background: transparent;
      border: none;
      color: #dbdee1;
      text-align: left;
      padding: 7px 8px;
      border-radius: 7px;
      cursor: pointer;
      font-size: 12px;
      font-weight: 600;
    }
    #buffcord-acc-menu .bc-menu-action:hover { background: #262933; color: #38bdf8; }

    /* Vencord-inspired BuffCord Settings & Plugins Modal */
    #buffcord-modal-backdrop {
      position: fixed;
      inset: 0;
      background: rgba(0, 0, 0, 0.72);
      z-index: 2147483200;
      display: none;
      align-items: center;
      justify-content: center;
      font-family: "Segoe UI", system-ui, sans-serif;
    }
    #buffcord-modal-backdrop.open { display: flex; }
    #buffcord-modal {
      width: min(820px, 94vw);
      max-height: 86vh;
      background: #14161b;
      border: 1px solid #2b2f3b;
      border-radius: 14px;
      display: flex;
      flex-direction: column;
      overflow: hidden;
      color: #f2f4f8;
      box-shadow: 0 24px 64px rgba(0, 0, 0, 0.7);
    }
    .bc-modal-header {
      padding: 14px 18px;
      background: #111317;
      border-bottom: 1px solid #252832;
      display: flex;
      align-items: center;
      justify-content: space-between;
    }
    .bc-modal-tabs {
      display: flex;
      gap: 6px;
      padding: 10px 18px;
      background: #111317;
      border-bottom: 1px solid #252832;
    }
    .bc-tab {
      background: transparent;
      border: 1px solid transparent;
      color: #98a2b3;
      padding: 6px 12px;
      border-radius: 7px;
      cursor: pointer;
      font-size: 12px;
      font-weight: 700;
    }
    .bc-tab:hover { background: #1e212a; color: #fff; }
    .bc-tab.active { background: #5865f2; color: #fff; }
    .bc-modal-body {
      padding: 16px 18px;
      overflow-y: auto;
      flex: 1;
    }
    .bc-plugin-grid {
      display: grid;
      grid-template-columns: repeat(auto-fill, minmax(340px, 1fr));
      gap: 10px;
    }
    .bc-plugin-card {
      background: #1b1e26;
      border: 1px solid #2a2e3a;
      border-radius: 10px;
      padding: 12px 14px;
      display: flex;
      flex-direction: column;
      gap: 6px;
    }
    .bc-plugin-top {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
    }
    .bc-plugin-name { font-weight: 700; font-size: 13px; color: #fff; }
    .bc-plugin-cat {
      font-size: 10px;
      padding: 2px 6px;
      border-radius: 4px;
      background: #272b36;
      color: #38bdf8;
      margin-left: 6px;
    }
    .bc-plugin-desc { font-size: 12px; color: #9ea6b4; line-height: 1.4; }
    .bc-gm-row {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 10px 12px;
      background: #1b1e26;
      border: 1px solid #2a2e3a;
      border-radius: 9px;
      margin-bottom: 8px;
    }
    .bc-gm-row label { font-size: 13px; font-weight: 600; }
    .bc-gm-row small { display: block; color: #98a2b3; font-size: 11px; margin-top: 2px; }
    .bc-select {
      background: #111317;
      color: #fff;
      border: 1px solid #323746;
      border-radius: 6px;
      padding: 5px 8px;
      font-size: 12px;
    }
    .bc-css-editor {
      width: 100%;
      min-height: 220px;
      background: #0e1014;
      color: #c8f3ff;
      border: 1px solid #2b2f3b;
      border-radius: 9px;
      padding: 12px;
      font-family: Consolas, "Cascadia Code", monospace;
      font-size: 12px;
      resize: vertical;
    }
    #buffcord-call-timer {
      margin-left: 6px;
      font-family: Consolas, monospace;
      font-size: 11px;
      font-weight: 700;
      color: #4ade80;
    }

    /* Call-Safe Game Mode Strip: collapses heavy UI paint while preserving live WebRTC calls */
    html.buffcord-call-strip [class*="chatContent"],
    html.buffcord-call-strip [class*="membersWrap"],
    html.buffcord-call-strip nav[aria-label*="Servers"] {
      visibility: hidden !important;
      contain: strict !important;
    }
    html.buffcord-call-strip * {
      animation: none !important;
      transition: none !important;
    }
  `;

  // Surgical bloat removal CSS — explicitly preserves Emojis, Edit Profile, Voice/Video & Screen Share!
  const ULTRA_LIGHT_STRIP_CSS = `
    /* Strip Nitro, Shop, Quests, Discovery bloat links */
    a[href="/store"],
    a[href="/shop"],
    a[href="/quest-home"],
    a[href="/discovery"],
    [data-list-item-id="guildsnav___guild-discover-button"],
    [data-list-item-id*="nitro"],
    [data-list-item-id*="shop"],
    /* Strip Nitro Gift button & App Launcher clutter in chat input (KEEPS Emoji Picker!) */
    button[aria-label*="Send a gift" i],
    button[aria-label*="Gift" i][class*="button"],
    [class*="appLauncher"],
    /* Strip Nitro / Boost / Shop / Profile upsell banners & cards */
    [class*="upsell"],
    [class*="premiumPromo"],
    [class*="nitroWheel"],
    [class*="shopCard"],
    [class*="questBanner"],
    [class*="trialBadge"],
    [class*="subscribeTooltip"],
    /* Strip heavy Avatar Decorations & animated Profile Effects overlays (massive RAM/GPU win) */
    img[src*="/avatar-decoration-presets/"],
    [class*="avatarDecoration"],
    [class*="profileEffects"],
    [class*="effectLayer"],
    [class*="burstGlow"] {
      display: none !important;
    }

    /* Disable expensive GPU backdrop-filter blurs that cause FPS drops in games */
    * {
      backdrop-filter: none !important;
      -webkit-backdrop-filter: none !important;
    }
  `;

  const MEMORY_SAVER_CSS = `
    /* Pause unnecessary CSS transitions & decorative pulses */
    [class*="avatar"]:not(:hover),
    [class*="icon"]:not(:hover) {
      transition: none !important;
    }
    img {
      image-rendering: auto;
    }
  `;

  const COMPACT_MODE_CSS = `
    [class*="cozyMessage"] {
      padding-top: 2px !important;
      padding-bottom: 2px !important;
      margin-top: 4px !important;
    }
  `;

  function ensureStyle(id, cssText) {
    let el = document.getElementById(id);
    if (!cssText) {
      if (el) el.remove();
      return;
    }
    if (!el) {
      el = document.createElement("style");
      el.id = id;
      (document.head || document.documentElement).appendChild(el);
    }
    if (el.textContent !== cssText) el.textContent = cssText;
  }

  function applyPluginStyles() {
    ensureStyle("buffcord-base-css", BASE_CSS);
    ensureStyle(
      "buffcord-strip-css",
      isPluginOn("ultra_light_strip") ? ULTRA_LIGHT_STRIP_CSS : ""
    );
    ensureStyle(
      "buffcord-memsaver-css",
      isPluginOn("memory_saver") ? MEMORY_SAVER_CSS : ""
    );
    ensureStyle(
      "buffcord-compact-css",
      isPluginOn("compact_mode") ? COMPACT_MODE_CSS : ""
    );
    ensureStyle(
      "buffcord-quick-css",
      isPluginOn("quick_css") ? (state.config && state.config.quick_css) || "" : ""
    );
  }

  // ---------------------------------------------------------------------------
  // 5. MemorySaver DOM Pruner + CallTimer + NoReplyMention + FavEmojiFirst
  // ---------------------------------------------------------------------------
  let callStartTime = null;

  function runLightweightMaintenance() {
    syncCallState();

    // MemorySaver: cap rendered message DOM nodes + lazy-decode images
    if (isPluginOn("memory_saver")) {
      try {
        const scroller = document.querySelector('[data-list-id="chat-messages"]');
        if (scroller) {
          const items = scroller.querySelectorAll('li[id^="chat-messages-"]');
          if (items.length > 160) {
            const removeCount = items.length - 140;
            for (let i = 0; i < removeCount; i++) {
              items[i].remove();
            }
          }
        }
        document.querySelectorAll("img:not([data-bc-opt])").forEach((img) => {
          img.setAttribute("data-bc-opt", "1");
          img.decoding = "async";
          img.loading = "lazy";
        });
      } catch (_) {}
    }

    // CallTimer (Vencord-inspired)
    if (isPluginOn("call_timer")) {
      const statusEl = document.querySelector('[class*="rtcConnectionStatus"]');
      if (statusEl) {
        if (!callStartTime) callStartTime = Date.now();
        let timer = document.getElementById("buffcord-call-timer");
        if (!timer) {
          timer = document.createElement("span");
          timer.id = "buffcord-call-timer";
          statusEl.appendChild(timer);
        }
        const secs = Math.floor((Date.now() - callStartTime) / 1000);
        const h = Math.floor(secs / 3600);
        const m = Math.floor((secs % 3600) / 60);
        const s = secs % 60;
        const pad = (n) => String(n).padStart(2, "0");
        timer.textContent = h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
      } else {
        callStartTime = null;
        const old = document.getElementById("buffcord-call-timer");
        if (old) old.remove();
      }
    }

    // NoReplyMention (Vencord-inspired): turn off auto-ping once per new reply bar
    if (isPluginOn("no_reply_mention")) {
      const mentionBtn = document.querySelector(
        '[class*="replyBar"] [role="switch"][aria-checked="true"]:not([data-bc-untoggled])'
      );
      if (mentionBtn) {
        mentionBtn.setAttribute("data-bc-untoggled", "1");
        mentionBtn.click();
      }
    }
  }

  // ---------------------------------------------------------------------------
  // 6. BuffCord Top Bar, Account Switcher & Vencord-Style Settings Modal
  // ---------------------------------------------------------------------------
  let activeModalTab = "plugins";

  function esc(str) {
    return String(str || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function updateBarCallBadge(inCall) {
    const badge = document.getElementById("bc-call-badge");
    if (badge) {
      badge.style.display = inCall ? "inline-flex" : "none";
    }
  }

  function mountBuffCordChrome() {
    if (!document.body) return;
    if (document.getElementById("buffcord-topbar")) return;

    const bar = document.createElement("div");
    bar.id = "buffcord-topbar";
    bar.innerHTML = `
      <div class="bc-group">
        <span class="bc-brand">
          <span class="bc-bolt">⚡</span>
          BuffCord <span class="bc-by">by Buffer</span>
        </span>
        <span class="bc-pill" id="bc-ram-pill" title="BuffCord Host RAM">RAM: -- MB</span>
        <button class="bc-btn" id="bc-acc-trigger" title="Switch or Add Discord Accounts">
          <span class="bc-acc-avatar" id="bc-cur-avatar">?</span>
          <span id="bc-cur-name">Accounts</span>
          <span>▾</span>
        </button>
      </div>
      <div class="bc-group">
        <span class="bc-pill call" id="bc-call-badge" style="display:none">🎙 Call-Safe Active</span>
        <button class="bc-btn" id="bc-hibernate-btn" title="Strip everything to Game Mode Ping-Only right now">
          🎮 Strip Now
        </button>
        <button class="bc-btn accent" id="bc-settings-btn" title="BuffCord Plugins &amp; Settings (Ctrl+Shift+B)">
          ⚙ BuffCord
        </button>
      </div>
    `;
    document.body.appendChild(bar);

    const accMenu = document.createElement("div");
    accMenu.id = "buffcord-acc-menu";
    document.body.appendChild(accMenu);

    const backdrop = document.createElement("div");
    backdrop.id = "buffcord-modal-backdrop";
    backdrop.innerHTML = `
      <div id="buffcord-modal">
        <div class="bc-modal-header">
          <div style="display:flex;align-items:center;gap:8px;font-weight:800;font-size:15px;">
            <span style="width:22px;height:22px;border-radius:6px;background:linear-gradient(135deg,#5865f2,#38bdf8);display:inline-grid;place-items:center;font-size:13px;">⚡</span>
            BuffCord Settings <span style="font-size:11px;color:#98a2b3;font-weight:600;">by Buffer • Vencord-Inspired</span>
          </div>
          <button class="bc-btn" id="bc-modal-close">✕ Close</button>
        </div>
        <div class="bc-modal-tabs">
          <button class="bc-tab active" data-tab="plugins">🧩 Plugins</button>
          <button class="bc-tab" data-tab="gamemode">🎮 Game Mode</button>
          <button class="bc-tab" data-tab="accounts">👥 Accounts</button>
          <button class="bc-tab" data-tab="quickcss">🎨 QuickCSS</button>
          <button class="bc-tab" data-tab="about">ℹ About</button>
        </div>
        <div class="bc-modal-body" id="bc-modal-body"></div>
      </div>
    `;
    document.body.appendChild(backdrop);

    // Wiring events
    document.getElementById("bc-acc-trigger").addEventListener("click", (e) => {
      e.stopPropagation();
      accMenu.classList.toggle("open");
      renderAccountMenu();
    });

    document.addEventListener("click", (e) => {
      if (!accMenu.contains(e.target) && e.target.id !== "bc-acc-trigger") {
        accMenu.classList.remove("open");
      }
    });

    document.getElementById("bc-hibernate-btn").addEventListener("click", () => {
      sendIpc({ type: "trigger_hibernate_now" });
    });

    document.getElementById("bc-settings-btn").addEventListener("click", () => {
      openSettingsModal();
    });

    document.getElementById("bc-modal-close").addEventListener("click", () => {
      backdrop.classList.remove("open");
    });

    backdrop.addEventListener("click", (e) => {
      if (e.target === backdrop) backdrop.classList.remove("open");
    });

    backdrop.querySelectorAll(".bc-tab").forEach((btn) => {
      btn.addEventListener("click", () => {
        activeModalTab = btn.getAttribute("data-tab");
        backdrop.querySelectorAll(".bc-tab").forEach((b) =>
          b.classList.toggle("active", b === btn)
        );
        renderModalTab();
      });
    });

    // Hotkey Ctrl+Shift+B toggles BuffCord Settings
    window.addEventListener("keydown", (e) => {
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "b") {
        e.preventDefault();
        if (backdrop.classList.contains("open")) {
          backdrop.classList.remove("open");
        } else {
          openSettingsModal();
        }
      }
    });

    renderTopBar();
  }

  function renderTopBar() {
    const ramPill = document.getElementById("bc-ram-pill");
    if (ramPill) {
      ramPill.textContent = "Host RAM: " + (state.ram_mb || 0) + " MB";
    }
    const active = (state.accounts || []).find((a) => a.is_active);
    const nameEl = document.getElementById("bc-cur-name");
    const avEl = document.getElementById("bc-cur-avatar");
    if (nameEl && avEl) {
      if (active) {
        nameEl.textContent = active.display_name || active.username;
        if (active.avatar_url) {
          avEl.innerHTML = `<img src="${esc(active.avatar_url)}" style="width:16px;height:16px;border-radius:50%;object-fit:cover;">`;
        } else {
          avEl.textContent = (active.display_name || active.username || "?")[0].toUpperCase();
        }
      } else {
        nameEl.textContent = "Sign In / Accounts";
        avEl.textContent = "+";
      }
    }
    updateBarCallBadge(lastReportedInCall || state.in_call);
  }

  function renderAccountMenu() {
    const menu = document.getElementById("buffcord-acc-menu");
    if (!menu) return;
    const accounts = state.accounts || [];
    let html = `<div class="bc-menu-head">BuffCord Multi-Account Switcher</div>`;
    if (!accounts.length) {
      html += `<div style="padding:8px;font-size:12px;color:#949ba4;">Sign in to save your first Discord account.</div>`;
    } else {
      for (const acc of accounts) {
        const av = acc.avatar_url
          ? `<img src="${esc(acc.avatar_url)}" alt="">`
          : `<span class="bc-init">${esc((acc.display_name || "?")[0].toUpperCase())}</span>`;
        html += `
          <div class="bc-acc-row ${acc.is_active ? "active" : ""}" data-switch="${esc(acc.profile_id)}">
            <div class="bc-acc-info">
              ${av}
              <div class="bc-acc-names">
                <div class="bc-acc-dn">${esc(acc.display_name)} ${acc.is_active ? "✓" : ""}</div>
                <div class="bc-acc-un">@${esc(acc.username)}</div>
              </div>
            </div>
            <button class="bc-del" data-del="${esc(acc.profile_id)}" title="Remove Account">✕</button>
          </div>
        `;
      }
    }
    html += `
      <div class="bc-sep"></div>
      <button class="bc-menu-action" id="bc-menu-add">+ Add Discord Account</button>
      <button class="bc-menu-action" id="bc-menu-launcher">🏠 Open Account Launcher</button>
    `;
    menu.innerHTML = html;

    menu.querySelectorAll("[data-switch]").forEach((row) => {
      row.addEventListener("click", (e) => {
        if (e.target.closest("[data-del]")) return;
        menu.classList.remove("open");
        sendIpc({ type: "switch_account", profile_id: row.getAttribute("data-switch") });
      });
    });
    menu.querySelectorAll("[data-del]").forEach((btn) => {
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        const pid = btn.getAttribute("data-del");
        if (confirm("Remove this account from BuffCord?")) {
          menu.classList.remove("open");
          sendIpc({ type: "remove_account", profile_id: pid });
        }
      });
    });
    const addBtn = document.getElementById("bc-menu-add");
    if (addBtn) {
      addBtn.addEventListener("click", () => {
        menu.classList.remove("open");
        sendIpc({ type: "add_account" });
      });
    }
    const launchBtn = document.getElementById("bc-menu-launcher");
    if (launchBtn) {
      launchBtn.addEventListener("click", () => {
        menu.classList.remove("open");
        sendIpc({ type: "open_launcher" });
      });
    }
  }

  function openSettingsModal() {
    sendIpc({ type: "get_state" });
    const backdrop = document.getElementById("buffcord-modal-backdrop");
    if (backdrop) {
      backdrop.classList.add("open");
      renderModalTab();
    }
  }

  function renderModalTab() {
    const body = document.getElementById("bc-modal-body");
    if (!body) return;

    if (activeModalTab === "plugins") {
      const catalog = state.plugin_catalog || [];
      body.innerHTML = `
        <div style="font-size:12px;color:#98a2b3;margin-bottom:12px;">
          Modular Vencord-inspired plugins built directly into BuffCord. Toggle any plugin live.
        </div>
        <div class="bc-plugin-grid">
          ${catalog
            .map((p) => {
              const checked = isPluginOn(p.id) ? "checked" : "";
              return `
                <div class="bc-plugin-card">
                  <div class="bc-plugin-top">
                    <div>
                      <span class="bc-plugin-name">${esc(p.name)}</span>
                      <span class="bc-plugin-cat">${esc(p.category)}</span>
                    </div>
                    <input type="checkbox" data-plugin="${esc(p.id)}" ${checked} style="width:16px;height:16px;accent-color:#5865f2;cursor:pointer;">
                  </div>
                  <div class="bc-plugin-desc">${esc(p.description)}</div>
                </div>
              `;
            })
            .join("")}
        </div>
      `;
      body.querySelectorAll("[data-plugin]").forEach((chk) => {
        chk.addEventListener("change", () => {
          const pid = chk.getAttribute("data-plugin");
          const enabled = !!chk.checked;
          if (!state.config.plugins) state.config.plugins = {};
          state.config.plugins[pid] = enabled;
          applyPluginStyles();
          sendIpc({ type: "toggle_plugin", plugin_id: pid, enabled });
        });
      });
      return;
    }

    if (activeModalTab === "gamemode") {
      const gm = (state.config && state.config.game_mode) || {};
      body.innerHTML = `
        <div class="bc-gm-row">
          <div>
            <label>Auto-Strip on Tab-Out (Game Mode Hibernate)</label>
            <small>Destroys WebView2 when switching to a game (~6 MB RAM) — keeps pure-Rust ping notifications.</small>
          </div>
          <input type="checkbox" id="gm-auto" ${gm.auto_hibernate ? "checked" : ""} style="width:17px;height:17px;accent-color:#5865f2;">
        </div>
        <div class="bc-gm-row">
          <div>
            <label>Tab-Out Strip Delay</label>
            <small>Wait time after focusing another window before stripping WebView2.</small>
          </div>
          <select class="bc-select" id="gm-delay">
            <option value="0" ${gm.hibernate_delay_ms === 0 ? "selected" : ""}>Instant (0s)</option>
            <option value="1500" ${gm.hibernate_delay_ms === 1500 ? "selected" : ""}>1.5 seconds (Recommended)</option>
            <option value="3000" ${gm.hibernate_delay_ms === 3000 ? "selected" : ""}>3 seconds</option>
            <option value="5000" ${gm.hibernate_delay_ms === 5000 ? "selected" : ""}>5 seconds</option>
          </select>
        </div>
        <div class="bc-gm-row">
          <div>
            <label>Close Button Minimizes to System Tray</label>
            <small>Keeps BuffCord stripped in the tray so you never miss a ping.</small>
          </div>
          <input type="checkbox" id="gm-tray" ${gm.close_to_tray ? "checked" : ""} style="width:17px;height:17px;accent-color:#5865f2;">
        </div>
        <div class="bc-gm-row">
          <div>
            <label>Play Ping Sound in Game Mode</label>
            <small>Plays BuffCord's built-in low-latency Rust audio chime when pinged.</small>
          </div>
          <input type="checkbox" id="gm-sound" ${gm.play_ping_sound ? "checked" : ""} style="width:17px;height:17px;accent-color:#5865f2;">
        </div>
        <div class="bc-gm-row">
          <div>
            <label>Show Windows Toast Notification on Ping</label>
            <small>Displays who pinged you and a message preview via Windows Notifications.</small>
          </div>
          <input type="checkbox" id="gm-toast" ${gm.show_toast_notifications ? "checked" : ""} style="width:17px;height:17px;accent-color:#5865f2;">
        </div>
        <div class="bc-gm-row">
          <div>
            <label>Alert on @everyone / @here Mentions</label>
            <small>Notify in Game Mode when someone uses @everyone or @here.</small>
          </div>
          <input type="checkbox" id="gm-everyone" ${gm.alert_on_everyone ? "checked" : ""} style="width:17px;height:17px;accent-color:#5865f2;">
        </div>
        <div class="bc-gm-row">
          <div>
            <label>Flash Taskbar on Ping</label>
            <small>Highlights BuffCord on your Windows taskbar when a ping arrives.</small>
          </div>
          <input type="checkbox" id="gm-flash" ${gm.flash_taskbar_on_ping ? "checked" : ""} style="width:17px;height:17px;accent-color:#5865f2;">
        </div>
        <div style="display:flex;gap:10px;margin-top:12px;">
          <button class="bc-btn accent" id="gm-save">💾 Save Game Mode Settings</button>
          <button class="bc-btn" id="gm-test">🔔 Test Ping Alert</button>
        </div>
      `;

      document.getElementById("gm-save").addEventListener("click", () => {
        sendIpc({
          type: "update_game_mode",
          auto_hibernate: document.getElementById("gm-auto").checked,
          hibernate_delay_ms: parseInt(document.getElementById("gm-delay").value, 10) || 1500,
          close_to_tray: document.getElementById("gm-tray").checked,
          play_ping_sound: document.getElementById("gm-sound").checked,
          show_toast_notifications: document.getElementById("gm-toast").checked,
          alert_on_everyone: document.getElementById("gm-everyone").checked,
          flash_taskbar_on_ping: document.getElementById("gm-flash").checked,
        });
      });
      document.getElementById("gm-test").addEventListener("click", () => {
        sendIpc({ type: "test_ping_notification" });
      });
      return;
    }

    if (activeModalTab === "accounts") {
      const accounts = state.accounts || [];
      body.innerHTML = `
        <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:12px;">
          <span style="font-size:12px;color:#98a2b3;">Each Discord account runs in its own isolated WebView2 profile with DPAPI-encrypted ping tokens.</span>
          <button class="bc-btn accent" id="modal-add-acc">+ Add Account</button>
        </div>
        ${
          accounts.length
            ? accounts
                .map(
                  (acc) => `
                <div class="bc-gm-row">
                  <div>
                    <label>${esc(acc.display_name)} ${acc.is_active ? "(Active)" : ""}</label>
                    <small>@${esc(acc.username)} • ${acc.has_ping_daemon_ready ? "Game Mode Ping Daemon Ready" : "Syncing session..."}</small>
                  </div>
                  <div style="display:flex;gap:8px;">
                    ${
                      acc.is_active
                        ? ""
                        : `<button class="bc-btn accent" data-mswitch="${esc(acc.profile_id)}">Switch</button>`
                    }
                    <button class="bc-btn" data-mdel="${esc(acc.profile_id)}" style="color:#ff8b8d;">Remove</button>
                  </div>
                </div>
              `
                )
                .join("")
            : `<div style="color:#98a2b3;font-size:13px;padding:12px;">No saved accounts yet. Sign into Discord or click + Add Account.</div>`
        }
      `;
      document.getElementById("modal-add-acc").addEventListener("click", () => {
        sendIpc({ type: "add_account" });
      });
      body.querySelectorAll("[data-mswitch]").forEach((b) => {
        b.addEventListener("click", () => {
          sendIpc({ type: "switch_account", profile_id: b.getAttribute("data-mswitch") });
        });
      });
      body.querySelectorAll("[data-mdel]").forEach((b) => {
        b.addEventListener("click", () => {
          if (confirm("Remove this account from BuffCord?")) {
            sendIpc({ type: "remove_account", profile_id: b.getAttribute("data-mdel") });
          }
        });
      });
      return;
    }

    if (activeModalTab === "quickcss") {
      body.innerHTML = `
        <div style="font-size:12px;color:#98a2b3;margin-bottom:8px;">
          Vencord-style QuickCSS — customize BuffCord's appearance with zero runtime overhead.
        </div>
        <textarea class="bc-css-editor" id="bc-css-input" placeholder="/* Example: */\n/* :root { --brand-experiment: #38bdf8; } */">${esc(
          (state.config && state.config.quick_css) || ""
        )}</textarea>
        <div style="margin-top:10px;display:flex;gap:8px;">
          <button class="bc-btn accent" id="bc-css-save">💾 Apply &amp; Save QuickCSS</button>
        </div>
      `;
      document.getElementById("bc-css-save").addEventListener("click", () => {
        const css = document.getElementById("bc-css-input").value;
        state.config.quick_css = css;
        applyPluginStyles();
        sendIpc({ type: "save_quick_css", css });
      });
      return;
    }

    body.innerHTML = `
      <div style="line-height:1.65;font-size:13px;color:#d0d5dd;">
        <h3 style="color:#fff;margin-bottom:8px;">⚡ BuffCord v${esc(state.version)} — Made by Buffer</h3>
        <p>Built in <strong>100% pure Rust</strong> for Windows gamers who refuse to let Discord eat 1 GB of RAM and ruin frametimes.</p>
        <p style="margin-top:8px;">Inspired by <a href="https://github.com/Vendicated/Vencord" target="_blank" style="color:#38bdf8;">Vencord</a>'s clean, modular architecture and bloat-fighting ethos.</p>
        <ul style="margin:10px 0 0 18px;color:#98a2b3;">
          <li><strong>Full Game Mode Hibernate:</strong> Tears down WebView2 on tab-out (~6 MB pure-Rust Gateway ping daemon).</li>
          <li><strong>Call-Safe Strip Mode:</strong> Keeps voice calls, video calls &amp; screen sharing running seamlessly while stripping chat paint.</li>
          <li><strong>Multi-Account Vault:</strong> Isolated WebView2 profiles + Windows DPAPI-encrypted ping tokens.</li>
          <li><strong>Zero Bloat, Full Essentials:</strong> Keeps Emojis, Edit Profile, DMs, Servers, Video &amp; Screen Sharing.</li>
        </ul>
      </div>
    `;
  }

  // ---------------------------------------------------------------------------
  // 7. Rust -> JS Callbacks
  // ---------------------------------------------------------------------------
  window.__buffcordReceiveState = function (snapshot) {
    if (!snapshot) return;
    state = snapshot;
    applyPluginStyles();
    renderTopBar();
    const backdrop = document.getElementById("buffcord-modal-backdrop");
    if (backdrop && backdrop.classList.contains("open")) {
      renderModalTab();
    }
    const menu = document.getElementById("buffcord-acc-menu");
    if (menu && menu.classList.contains("open")) {
      renderAccountMenu();
    }
  };

  window.__buffcordEnterCallSafeStrip = function () {
    document.documentElement.classList.add("buffcord-call-strip");
  };

  window.__buffcordExitCallSafeStrip = function () {
    document.documentElement.classList.remove("buffcord-call-strip");
  };

  // Boot once DOM exists
  function boot() {
    applyPluginStyles();
    mountBuffCordChrome();
    sendIpc({ type: "get_state" });
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot, { once: true });
  } else {
    boot();
  }

  // Periodic lightweight maintenance (every 1.5s) + RAM refresh (every 8s)
  setInterval(() => {
    if (!document.getElementById("buffcord-topbar") && document.body) {
      mountBuffCordChrome();
    }
    runLightweightMaintenance();
  }, 1500);

  setInterval(() => {
    sendIpc({ type: "get_state" });
  }, 8000);
})();
