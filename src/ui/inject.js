/*
 * BuffCord Runtime Engine — Made by Buffer
 * Native-Discord UI integration (zero emojis), sub-millisecond TurboChannelCache
 * (hover prefetch + SWR cache across fetch & XHR), Instant Resume SPA routing,
 * authentic Discord default ping sound capture, Vencord-inspired plugins & WebScreenShareFixes.
 */
(function () {
  "use strict";
  if (window.__BUFFCORD_INITIALIZED__) return;
  window.__BUFFCORD_INITIALIZED__ = true;

  const isDiscordHost =
    typeof location !== "undefined" &&
    /(^|\.)discord\.com$/i.test(location.hostname || "");
  if (!isDiscordHost) return;

  // ---------------------------------------------------------------------------
  // IPC Helper & State
  // ---------------------------------------------------------------------------
  function sendIpc(payload) {
    try {
      const raw = JSON.stringify(payload);
      if (window.ipc && typeof window.ipc.postMessage === "function") {
        window.ipc.postMessage(raw);
      } else if (window.__BuffCordAndroid && typeof window.__BuffCordAndroid.postMessage === "function") {
        window.__BuffCordAndroid.postMessage(raw);
      }
    } catch (_) {}
  }

  let state = {
    version: "2.1.0",
    active_profile_id: null,
    accounts: [],
    config: {
      game_mode: {
        auto_hibernate: true,
        instant_resume: true,
        hibernate_delay_ms: 1500,
        close_to_tray: true,
        play_ping_sound: true,
        show_toast_notifications: true,
        alert_on_everyone: true,
        flash_taskbar_on_ping: true,
      },
      plugins: {
        turbo_cache: true,
        no_track: true,
        game_mode_hibernate: true,
        web_screen_share_fixes: true,
        memory_saver: true,
        call_timer: true,
        clear_urls: true,
        fav_emoji_first: true,
        hide_nitro_upsells: false,
        no_reply_mention: false,
        silent_typing: false,
        compact_mode: false,
        quick_css: true,
      },
      quick_css: "",
    },
    plugin_catalog: [],
    ram: { total_mb: 0, host_mb: 0, webview_mb: 0, process_count: 1 },
    in_call: false,
    auto_hibernate_active: true,
    has_cached_discord_ping: false,
  };

  function isPluginOn(id) {
    return !!(state.config && state.config.plugins && state.config.plugins[id]);
  }

  // ---------------------------------------------------------------------------
  // 1. NoTrack (Strict Telemetry-Only: keeps Quests, Profiles & all features!)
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
    /\/api\/v\d+\/(science|metrics|track)(\?|$)|sentry\.io|google-analytics\.com|googletagmanager\.com/i;
  const TYPING_RE = /\/api\/v\d+\/channels\/\d+\/typing$/i;
  const USERS_ME_RE = /\/api\/v\d+\/users\/@me(\?|$)/i;
  const CHANNEL_MSGS_RE = /\/api\/v\d+\/channels\/(\d+)\/messages(\?.*)?$/i;
  const USER_PROFILE_RE = /\/api\/v\d+\/users\/(\d+)\/profile(\?.*)?$/i;

  let capturedToken = null;
  let capturedUserId = null;

  const origFetch = window.fetch.bind(window);

  function reportToken(rawToken) {
    if (!rawToken || typeof rawToken !== "string") return;
    const clean = rawToken.replace(/^"|"$/g, "").trim();
    if (!clean || clean === "undefined" || clean === "null" || clean.length < 20) return;
    if (clean === capturedToken) return;
    capturedToken = clean;
    sendIpc({ type: "token_captured", token: clean });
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

  // ---------------------------------------------------------------------------
  // 2. TurboChannelCache: Sub-millisecond Hover Prefetch + SWR Cache (fetch & XHR)
  // ---------------------------------------------------------------------------
  const CHANNEL_CACHE_TTL_MS = 10000;
  const PROFILE_CACHE_TTL_MS = 45000;
  const MAX_CACHE_ENTRIES = 80;

  // Map<normalizedUrl, { status, contentType, bodyText, fetchedAt, kind, entityId }>
  const apiCache = new Map();
  // Map<normalizedUrl, Promise<{ status, contentType, bodyText } | null>>
  const inflightPrefetch = new Map();
  let lastPrefetchAt = 0;

  function classifyCacheableGet(rawUrl) {
    if (!isPluginOn("turbo_cache") || !rawUrl) return null;
    try {
      const u = new URL(rawUrl, location.origin);
      if (!/(^|\.)discord\.com$/i.test(u.hostname)) return null;

      const cm = u.pathname.match(/^\/api\/v\d+\/channels\/(\d+)\/messages$/i);
      if (cm) {
        // Only cache the latest messages view (never paginated history queries)
        if (
          u.searchParams.has("before") ||
          u.searchParams.has("after") ||
          u.searchParams.has("around")
        ) {
          return null;
        }
        const limit = u.searchParams.get("limit") || "50";
        return {
          key: "ch:" + cm[1] + ":" + limit,
          kind: "channel",
          entityId: cm[1],
          ttl: CHANNEL_CACHE_TTL_MS,
          fetchUrl: "https://discord.com/api/v9/channels/" + cm[1] + "/messages?limit=" + limit,
        };
      }

      const pm = u.pathname.match(/^\/api\/v\d+\/users\/(\d+)\/profile$/i);
      if (pm) {
        return {
          key: "pr:" + pm[1] + ":" + u.search,
          kind: "profile",
          entityId: pm[1],
          ttl: PROFILE_CACHE_TTL_MS,
          fetchUrl: u.toString(),
        };
      }
    } catch (_) {}
    return null;
  }

  function invalidateEntityCache(kind, entityId) {
    if (!entityId) return;
    const prefix = (kind === "channel" ? "ch:" : "pr:") + entityId + ":";
    for (const k of apiCache.keys()) {
      if (k.startsWith(prefix)) apiCache.delete(k);
    }
  }

  function putCache(meta, status, contentType, bodyText) {
    if (!meta || status !== 200 || !bodyText) return;
    if (apiCache.has(meta.key)) apiCache.delete(meta.key);
    apiCache.set(meta.key, {
      status,
      contentType: contentType || "application/json",
      bodyText,
      fetchedAt: Date.now(),
      kind: meta.kind,
      entityId: meta.entityId,
    });
    while (apiCache.size > MAX_CACHE_ENTRIES) {
      const oldest = apiCache.keys().next().value;
      apiCache.delete(oldest);
    }
  }

  function getFreshCache(meta) {
    if (!meta) return null;
    const entry = apiCache.get(meta.key);
    if (!entry) return null;
    if (Date.now() - entry.fetchedAt > meta.ttl) {
      apiCache.delete(meta.key);
      return null;
    }
    return entry;
  }

  function startBackgroundPrefetch(meta) {
    if (!meta || !capturedToken || !isPluginOn("turbo_cache")) return;
    const existing = apiCache.get(meta.key);
    if (existing && Date.now() - existing.fetchedAt < 4000) return;
    if (inflightPrefetch.has(meta.key)) return;

    const now = Date.now();
    if (now - lastPrefetchAt < 55) return;
    lastPrefetchAt = now;

    const p = origFetch(meta.fetchUrl, {
      method: "GET",
      credentials: "include",
      headers: { Authorization: capturedToken },
    })
      .then((res) => {
        if (!res || !res.ok) return null;
        const ct = res.headers.get("content-type") || "application/json";
        return res.text().then((txt) => {
          const item = { status: res.status, contentType: ct, bodyText: txt };
          putCache(meta, res.status, ct, txt);
          return item;
        });
      })
      .catch(() => null)
      .finally(() => {
        inflightPrefetch.delete(meta.key);
      });

    inflightPrefetch.set(meta.key, p);
  }

  function prefetchChannelById(channelId) {
    if (!channelId || !/^\d{16,22}$/.test(channelId)) return;
    startBackgroundPrefetch({
      key: "ch:" + channelId + ":50",
      kind: "channel",
      entityId: channelId,
      ttl: CHANNEL_CACHE_TTL_MS,
      fetchUrl: "https://discord.com/api/v9/channels/" + channelId + "/messages?limit=50",
    });
  }

  // Hover & pointer-down speculative prefetch on channel / DM links
  let hoverPrefetchTimer = null;
  function extractChannelIdFromEl(target) {
    if (!target || !target.closest) return null;
    const link = target.closest('a[href^="/channels/"]');
    if (!link) return null;
    const href = link.getAttribute("href") || "";
    const parts = href.split("/").filter(Boolean);
    if (parts.length >= 3 && parts[0] === "channels" && /^\d{16,22}$/.test(parts[2])) {
      return parts[2];
    }
    return null;
  }

  document.addEventListener(
    "pointerover",
    (e) => {
      if (!isPluginOn("turbo_cache") || !capturedToken) return;
      const cid = extractChannelIdFromEl(e.target);
      if (!cid) return;
      if (hoverPrefetchTimer) clearTimeout(hoverPrefetchTimer);
      hoverPrefetchTimer = setTimeout(() => prefetchChannelById(cid), 35);
    },
    true
  );

  document.addEventListener(
    "pointerdown",
    (e) => {
      if (!isPluginOn("turbo_cache") || !capturedToken || e.button !== 0) return;
      const cid = extractChannelIdFromEl(e.target);
      if (cid) prefetchChannelById(cid);
    },
    true
  );

  document.addEventListener(
    "touchstart",
    (e) => {
      if (!isPluginOn("turbo_cache") || !capturedToken) return;
      const cid = extractChannelIdFromEl(e.target);
      if (cid) prefetchChannelById(cid);
    },
    { capture: true, passive: true }
  );

  // Wrap fetch BEFORE Discord loads
  window.fetch = function (input, init) {
    try {
      const url = typeof input === "string" ? input : input && input.url ? input.url : "";
      const method = ((init && init.method) || "GET").toUpperCase();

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

      // Invalidate cache on writes
      if (method !== "GET") {
        const cm = url.match(CHANNEL_MSGS_RE);
        if (cm) invalidateEntityCache("channel", cm[1]);
        if (USERS_ME_RE.test(url)) apiCache.clear();
      }

      // TurboChannelCache hit or in-flight join on GET
      const cacheMeta = method === "GET" ? classifyCacheableGet(url) : null;
      if (cacheMeta) {
        const hit = getFreshCache(cacheMeta);
        if (hit) {
          // Silently refresh in background if older than 3s so messages stay fresh
          if (cacheMeta.kind === "channel" && Date.now() - hit.fetchedAt > 3000) {
            startBackgroundPrefetch(cacheMeta);
          }
          return Promise.resolve(
            new Response(hit.bodyText, {
              status: hit.status,
              headers: { "content-type": hit.contentType },
            })
          );
        }
        const pending = inflightPrefetch.get(cacheMeta.key);
        if (pending) {
          return pending.then((item) => {
            if (item) {
              return new Response(item.bodyText, {
                status: item.status,
                headers: { "content-type": item.contentType },
              });
            }
            return origFetch(input, init);
          });
        }
      }

      const promise = origFetch(input, init);
      if (cacheMeta) {
        promise
          .then((res) => {
            if (res && res.ok) {
              const ct = res.headers.get("content-type") || "application/json";
              res
                .clone()
                .text()
                .then((txt) => putCache(cacheMeta, res.status, ct, txt))
                .catch(() => {});
            }
          })
          .catch(() => {});
      }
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

  // Wrap XMLHttpRequest BEFORE Discord loads (Discord superagent uses XHR for REST!)
  const origXhrOpen = XMLHttpRequest.prototype.open;
  const origXhrSend = XMLHttpRequest.prototype.send;
  const origXhrSetHeader = XMLHttpRequest.prototype.setRequestHeader;
  const origXhrAbort = XMLHttpRequest.prototype.abort;

  XMLHttpRequest.prototype.abort = function () {
    this.__bc_aborted = true;
    return origXhrAbort.apply(this, arguments);
  };

  function fulfillXhrFromCache(xhr, url, item) {
    if (xhr.__bc_aborted) return;
    const bodyText = item.bodyText;
    const status = item.status || 200;
    const contentType = item.contentType || "application/json";

    let parsedResp = bodyText;
    if (xhr.responseType === "json") {
      try {
        parsedResp = JSON.parse(bodyText);
      } catch (_) {
        parsedResp = null;
      }
    }

    const headerStr = "content-type: " + contentType + "\r\n";
    const defineRO = (prop, val) => {
      try {
        Object.defineProperty(xhr, prop, { configurable: true, get: () => val });
      } catch (_) {}
    };

    defineRO("status", status);
    defineRO("statusText", status === 200 ? "OK" : "");
    defineRO("responseURL", url);
    defineRO("responseText", bodyText);
    defineRO("response", parsedResp);

    xhr.getAllResponseHeaders = () => headerStr;
    xhr.getResponseHeader = (name) =>
      String(name || "").toLowerCase() === "content-type" ? contentType : null;

    defineRO("readyState", 4);
    try {
      xhr.dispatchEvent(new Event("readystatechange"));
      xhr.dispatchEvent(new ProgressEvent("load", { loaded: bodyText.length, total: bodyText.length }));
      xhr.dispatchEvent(new ProgressEvent("loadend", { loaded: bodyText.length, total: bodyText.length }));
    } catch (_) {}
  }

  XMLHttpRequest.prototype.open = function (method, url) {
    this.__bc_aborted = false;
    this.__bc_url = typeof url === "string" ? url : String(url || "");
    this.__bc_method = String(method || "GET").toUpperCase();
    this.__bc_blocked =
      (isPluginOn("no_track") && BLOCKED_TELEMETRY_RE.test(this.__bc_url)) ||
      (isPluginOn("silent_typing") &&
        this.__bc_method === "POST" &&
        TYPING_RE.test(this.__bc_url));
    this.__bc_cache_meta =
      !this.__bc_blocked && this.__bc_method === "GET"
        ? classifyCacheableGet(this.__bc_url)
        : null;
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
    const sendArgs = arguments;
    if (this.__bc_blocked) {
      try {
        Object.defineProperty(this, "status", { configurable: true, value: 204 });
        Object.defineProperty(this, "readyState", { configurable: true, value: 4 });
        this.dispatchEvent(new Event("readystatechange"));
        this.dispatchEvent(new ProgressEvent("load"));
        this.dispatchEvent(new ProgressEvent("loadend"));
      } catch (_) {}
      return;
    }

    // Invalidate cache on write calls
    if (this.__bc_method !== "GET" && this.__bc_url) {
      const cm = this.__bc_url.match(CHANNEL_MSGS_RE);
      if (cm) invalidateEntityCache("channel", cm[1]);
      if (USERS_ME_RE.test(this.__bc_url)) apiCache.clear();
    }

    const canUseTextCache =
      this.__bc_cache_meta &&
      (!this.responseType || this.responseType === "text" || this.responseType === "json");

    if (canUseTextCache) {
      const meta = this.__bc_cache_meta;
      const hit = getFreshCache(meta);
      if (hit) {
        if (meta.kind === "channel" && Date.now() - hit.fetchedAt > 3000) {
          startBackgroundPrefetch(meta);
        }
        queueMicrotask(() => fulfillXhrFromCache(this, this.__bc_url, hit));
        return;
      }
      const pending = inflightPrefetch.get(meta.key);
      if (pending) {
        pending.then((item) => {
          if (this.__bc_aborted) return;
          if (item) {
            fulfillXhrFromCache(this, this.__bc_url, item);
          } else {
            origXhrSend.apply(this, sendArgs);
          }
        });
        return;
      }

      // Miss: listen for response and populate cache
      this.addEventListener("load", () => {
        try {
          if (this.status === 200) {
            const ct = this.getResponseHeader("content-type") || "application/json";
            const txt =
              this.responseType === "json"
                ? JSON.stringify(this.response)
                : typeof this.responseText === "string"
                  ? this.responseText
                  : null;
            if (txt) putCache(meta, 200, ct, txt);
          }
        } catch (_) {}
      });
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

    return origXhrSend.apply(this, sendArgs);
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
  // 3. Official Default Discord Ping Sound Capture (`message1` -> Rust WAV)
  // ---------------------------------------------------------------------------
  let pingCaptureAttempted = false;
  let pingCaptureInFlight = false;

  function encodeMonoWavBase64(audioBuffer) {
    const sampleRate = audioBuffer.sampleRate || 44100;
    const numChannels = audioBuffer.numberOfChannels || 1;
    const len = audioBuffer.length;
    const dataBytes = len * 2;
    const buf = new ArrayBuffer(44 + dataBytes);
    const view = new DataView(buf);

    const writeStr = (off, s) => {
      for (let i = 0; i < s.length; i++) view.setUint8(off + i, s.charCodeAt(i));
    };
    writeStr(0, "RIFF");
    view.setUint32(4, 36 + dataBytes, true);
    writeStr(8, "WAVE");
    writeStr(12, "fmt ");
    view.setUint32(16, 16, true);
    view.setUint16(20, 1, true); // PCM
    view.setUint16(22, 1, true); // mono
    view.setUint32(24, sampleRate, true);
    view.setUint32(28, sampleRate * 2, true);
    view.setUint16(32, 2, true);
    view.setUint16(34, 16, true);
    writeStr(36, "data");
    view.setUint32(40, dataBytes, true);

    const ch0 = audioBuffer.getChannelData(0);
    const ch1 = numChannels > 1 ? audioBuffer.getChannelData(1) : null;
    let offset = 44;
    for (let i = 0; i < len; i++) {
      const sample = ch1 ? (ch0[i] + ch1[i]) * 0.5 : ch0[i];
      const clamped = Math.max(-1, Math.min(1, sample));
      view.setInt16(offset, clamped < 0 ? clamped * 0x8000 : clamped * 0x7fff, true);
      offset += 2;
    }

    const bytes = new Uint8Array(buf);
    let bin = "";
    const chunk = 0x8000;
    for (let i = 0; i < bytes.length; i += chunk) {
      bin += String.fromCharCode.apply(null, bytes.subarray(i, i + chunk));
    }
    return btoa(bin);
  }

  async function tryDecodeAndCacheAudioUrl(url) {
    if (!url || state.has_cached_discord_ping || pingCaptureInFlight) return false;
    pingCaptureInFlight = true;
    try {
      const res = await origFetch(url, { credentials: "same-origin" });
      if (!res || !res.ok) return false;
      const arr = await res.arrayBuffer();
      if (!arr || arr.byteLength < 512 || arr.byteLength > 250000) return false;
      const Ctx = window.AudioContext || window.webkitAudioContext;
      if (!Ctx) return false;
      const ctx = new Ctx();
      try {
        const decoded = await ctx.decodeAudioData(arr);
        if (decoded && decoded.duration > 0.05 && decoded.duration < 3.0) {
          const wavBase64 = encodeMonoWavBase64(decoded);
          sendIpc({ type: "cache_ping_sound", wav_base64: wavBase64 });
          state.has_cached_discord_ping = true;
          return true;
        }
      } finally {
        try {
          await ctx.close();
        } catch (_) {}
      }
    } catch (_) {
    } finally {
      pingCaptureInFlight = false;
    }
    return false;
  }

  function findMessage1UrlFromWebpack() {
    try {
      const chunk = window.webpackChunkdiscord_app;
      if (!Array.isArray(chunk)) return null;
      let foundUrl = null;
      const sym = Symbol("bc_snd");
      chunk.push([
        [sym],
        {},
        (req) => {
          if (!req || !req.m) return;
          for (const id of Object.keys(req.m)) {
            const src = String(req.m[id] || "");
            if (src.includes("./message1.mp3") || src.includes('"message1"')) {
              try {
                const mod = req(id);
                if (typeof mod === "function" && typeof mod.keys === "function") {
                  const keys = mod.keys();
                  if (keys.includes("./message1.mp3")) {
                    const resolved = mod("./message1.mp3");
                    if (typeof resolved === "string" && resolved.endsWith(".mp3")) {
                      foundUrl = resolved.startsWith("http")
                        ? resolved
                        : location.origin + (resolved.startsWith("/") ? resolved : "/assets/" + resolved);
                      return;
                    }
                  }
                }
              } catch (_) {}
            }
          }
        },
      ]);
      chunk.pop();
      return foundUrl;
    } catch (_) {
      return null;
    }
  }

  async function captureOfficialDiscordPing() {
    if (pingCaptureAttempted || state.has_cached_discord_ping) return;
    pingCaptureAttempted = true;

    const candidates = [];
    const wpUrl = findMessage1UrlFromWebpack();
    if (wpUrl) candidates.push(wpUrl);
    candidates.push(
      "https://discord.com/assets/dd920c06a01e5bb8b09678581e29d56f.mp3",
      "https://discord.com/assets/84c9fa3d07da865278bd77c97d952db4.mp3"
    );

    for (const url of candidates) {
      if (await tryDecodeAndCacheAudioUrl(url)) return;
    }
  }

  // Passively hook window.Audio so if Discord plays message1 and we haven't cached it yet, we catch it
  if (typeof window.Audio === "function") {
    const OrigAudio = window.Audio;
    window.Audio = function (src) {
      if (
        !state.has_cached_discord_ping &&
        typeof src === "string" &&
        /\/assets\/[a-f0-9]+\.mp3$/i.test(src) &&
        /dd920c06|84c9fa3d/i.test(src)
      ) {
        tryDecodeAndCacheAudioUrl(src);
      }
      return new OrigAudio(src);
    };
    window.Audio.prototype = OrigAudio.prototype;
    Object.setPrototypeOf(window.Audio, OrigAudio);
  }

  // ---------------------------------------------------------------------------
  // 4. WebScreenShareFixes (Vencord-inspired) + Accurate Call Detection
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
      updateCallBadge(inCall);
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

      const origSetRemote = pc.setRemoteDescription.bind(pc);
      pc.setRemoteDescription = function (desc) {
        try {
          if (isPluginOn("web_screen_share_fixes") && desc && desc.sdp) {
            let sdp = desc.sdp;
            sdp = sdp.replace(/x-google-max-bitrate=\d+/g, "x-google-max-bitrate=80000");
            sdp = addFmtpParams(sdp, /^(H264|H265|VP8|VP9|AV1)$/i, {
              "x-google-start-bitrate": "2500",
            });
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

  // Vencord WebScreenShareFixes: fix Discord's stream thumbnail srcObject memory leak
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

  // Dialog guard for screen share picker, camera/mic prompts, and file/avatar uploads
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
  // 5. ClearURLs (Vencord-inspired)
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
  // 6. Native-Discord Integrated Styles (ZERO #app-mount shift, ZERO broken popouts)
  // ---------------------------------------------------------------------------
  const BASE_CSS = `
    /* Native-integrated controls sitting cleanly inside Discord's existing 32px top bar */
    #bc-top-left,
    #bc-top-right {
      position: fixed;
      top: 0;
      height: 32px;
      display: flex;
      align-items: center;
      gap: 4px;
      z-index: 101;
      font-family: "gg sans", "Noto Sans", "Segoe UI", system-ui, sans-serif;
      font-size: 12px;
      user-select: none;
      pointer-events: auto;
    }
    #bc-top-left { left: 10px; }
    #bc-top-right { right: 86px; }
    html.bc-fullscreen #bc-top-left,
    html.bc-fullscreen #bc-top-right { display: none !important; }

    .bc-nav-btn {
      height: 24px;
      padding: 0 7px;
      border: none;
      border-radius: 4px;
      background: transparent;
      color: #b5bac1;
      font-family: inherit;
      font-size: 12px;
      font-weight: 500;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      gap: 5px;
      transition: background 80ms ease, color 80ms ease;
    }
    .bc-nav-btn:hover {
      background: rgba(78, 80, 88, 0.4);
      color: #f2f3f5;
    }
    .bc-nav-icon-btn {
      width: 26px;
      height: 24px;
      padding: 0;
      border: none;
      border-radius: 4px;
      background: transparent;
      color: #b5bac1;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      transition: background 80ms ease, color 80ms ease;
    }
    .bc-nav-icon-btn:hover {
      background: rgba(78, 80, 88, 0.4);
      color: #f2f3f5;
    }
    .bc-avatar-mini {
      width: 16px;
      height: 16px;
      border-radius: 50%;
      background: #5865f2;
      color: #fff;
      font-size: 9px;
      font-weight: 700;
      display: inline-grid;
      place-items: center;
      overflow: hidden;
      flex-shrink: 0;
    }
    .bc-avatar-mini img {
      width: 100%;
      height: 100%;
      object-fit: cover;
    }
    .bc-ram-readout {
      font-size: 11px;
      font-weight: 500;
      color: #949ba4;
      padding: 0 6px;
      height: 24px;
      display: inline-flex;
      align-items: center;
      border-radius: 4px;
      font-variant-numeric: tabular-nums;
      cursor: default;
    }
    .bc-ram-readout:hover {
      background: rgba(78, 80, 88, 0.25);
      color: #dbdee1;
    }
    .bc-call-chip {
      height: 20px;
      padding: 0 7px;
      border-radius: 4px;
      background: rgba(35, 165, 90, 0.16);
      color: #23a55a;
      font-size: 11px;
      font-weight: 600;
      display: none;
      align-items: center;
      gap: 5px;
      margin-right: 4px;
    }
    .bc-call-dot {
      width: 6px;
      height: 6px;
      border-radius: 50%;
      background: #23a55a;
    }

    /* Native Discord Context Menu style Account Switcher */
    #buffcord-acc-menu {
      position: fixed;
      top: 34px;
      left: 10px;
      width: 248px;
      background: #111214;
      border: 1px solid rgba(255, 255, 255, 0.06);
      border-radius: 6px;
      padding: 6px;
      box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45);
      z-index: 99998;
      font-family: "gg sans", "Noto Sans", "Segoe UI", system-ui, sans-serif;
      color: #dbdee1;
      display: none;
    }
    #buffcord-acc-menu.open { display: block; }
    #buffcord-acc-menu .bc-menu-head {
      font-size: 11px;
      text-transform: uppercase;
      letter-spacing: 0.02em;
      color: #949ba4;
      padding: 4px 8px 6px;
      font-weight: 700;
    }
    #buffcord-acc-menu .bc-acc-row {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 6px 8px;
      border-radius: 4px;
      cursor: pointer;
      gap: 8px;
    }
    #buffcord-acc-menu .bc-acc-row:hover {
      background: #4752c4;
      color: #fff;
    }
    #buffcord-acc-menu .bc-acc-row:hover .bc-acc-un { color: rgba(255, 255, 255, 0.8); }
    #buffcord-acc-menu .bc-acc-row.active {
      background: rgba(88, 101, 242, 0.16);
    }
    #buffcord-acc-menu .bc-acc-row.active:hover {
      background: #4752c4;
    }
    #buffcord-acc-menu .bc-acc-info {
      display: flex;
      align-items: center;
      gap: 8px;
      min-width: 0;
      flex: 1;
    }
    #buffcord-acc-menu .bc-acc-info img,
    #buffcord-acc-menu .bc-acc-info .bc-init {
      width: 24px;
      height: 24px;
      border-radius: 50%;
      flex-shrink: 0;
      object-fit: cover;
      background: #5865f2;
      color: #fff;
      display: grid;
      place-items: center;
      font-weight: 600;
      font-size: 11px;
    }
    #buffcord-acc-menu .bc-acc-names { min-width: 0; }
    #buffcord-acc-menu .bc-acc-dn {
      font-size: 13px;
      font-weight: 500;
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
      display: flex;
      align-items: center;
      gap: 5px;
    }
    #buffcord-acc-menu .bc-acc-un { font-size: 11px; color: #949ba4; }
    #buffcord-acc-menu .bc-del {
      background: transparent;
      border: none;
      color: #949ba4;
      cursor: pointer;
      width: 22px;
      height: 22px;
      border-radius: 4px;
      display: inline-grid;
      place-items: center;
      flex-shrink: 0;
    }
    #buffcord-acc-menu .bc-del:hover {
      color: #fff;
      background: #da373c;
    }
    #buffcord-acc-menu .bc-sep {
      height: 1px;
      background: rgba(255, 255, 255, 0.06);
      margin: 4px 2px;
    }
    #buffcord-acc-menu .bc-menu-action {
      width: 100%;
      background: transparent;
      border: none;
      color: #dbdee1;
      text-align: left;
      padding: 7px 8px;
      border-radius: 4px;
      cursor: pointer;
      font-family: inherit;
      font-size: 13px;
      font-weight: 500;
      display: flex;
      align-items: center;
      gap: 8px;
    }
    #buffcord-acc-menu .bc-menu-action:hover {
      background: #4752c4;
      color: #fff;
    }

    /* Native Discord User Settings style Modal */
    #buffcord-modal-backdrop {
      position: fixed;
      inset: 0;
      background: rgba(0, 0, 0, 0.7);
      z-index: 99999;
      display: none;
      align-items: center;
      justify-content: center;
      font-family: "gg sans", "Noto Sans", "Segoe UI", system-ui, sans-serif;
    }
    #buffcord-modal-backdrop.open { display: flex; }
    #buffcord-modal {
      width: min(880px, 92vw);
      height: min(640px, 86vh);
      background: #313338;
      border-radius: 8px;
      display: flex;
      overflow: hidden;
      color: #dbdee1;
      box-shadow: 0 12px 48px rgba(0, 0, 0, 0.55);
      border: 1px solid rgba(255, 255, 255, 0.06);
    }
    .bc-sidebar {
      width: 210px;
      background: #2b2d31;
      padding: 18px 10px;
      display: flex;
      flex-direction: column;
      gap: 2px;
      flex-shrink: 0;
    }
    .bc-sidebar-cat {
      font-size: 11px;
      font-weight: 700;
      text-transform: uppercase;
      letter-spacing: 0.02em;
      color: #949ba4;
      padding: 6px 10px 6px;
    }
    .bc-tab {
      background: transparent;
      border: none;
      color: #b5bac1;
      padding: 7px 10px;
      border-radius: 4px;
      cursor: pointer;
      font-family: inherit;
      font-size: 14px;
      font-weight: 500;
      text-align: left;
      display: flex;
      align-items: center;
      gap: 8px;
      transition: background 80ms ease, color 80ms ease;
    }
    .bc-tab:hover {
      background: rgba(78, 80, 88, 0.3);
      color: #dbdee1;
    }
    .bc-tab.active {
      background: rgba(78, 80, 88, 0.6);
      color: #f2f3f5;
      font-weight: 600;
    }
    .bc-sidebar-foot {
      margin-top: auto;
      padding: 10px 10px 0;
      border-top: 1px solid rgba(255, 255, 255, 0.06);
      font-size: 11px;
      color: #949ba4;
      line-height: 1.5;
    }
    .bc-content-wrap {
      flex: 1;
      display: flex;
      flex-direction: column;
      min-width: 0;
      background: #313338;
    }
    .bc-content-head {
      padding: 18px 24px 12px;
      display: flex;
      align-items: center;
      justify-content: space-between;
      border-bottom: 1px solid rgba(255, 255, 255, 0.06);
    }
    .bc-content-title {
      font-size: 18px;
      font-weight: 700;
      color: #f2f3f5;
    }
    .bc-esc-wrap {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 3px;
      cursor: pointer;
      background: transparent;
      border: none;
      color: #b5bac1;
    }
    .bc-esc-circle {
      width: 32px;
      height: 32px;
      border-radius: 50%;
      border: 2px solid #b5bac1;
      display: grid;
      place-items: center;
      transition: background 100ms ease, color 100ms ease, border-color 100ms ease;
    }
    .bc-esc-wrap:hover .bc-esc-circle {
      background: rgba(78, 80, 88, 0.4);
      border-color: #f2f3f5;
      color: #f2f3f5;
    }
    .bc-esc-label {
      font-size: 10px;
      font-weight: 700;
      letter-spacing: 0.04em;
    }
    .bc-modal-body {
      padding: 18px 24px 24px;
      overflow-y: auto;
      flex: 1;
    }
    .bc-section-desc {
      font-size: 13px;
      color: #b5bac1;
      margin-bottom: 16px;
      line-height: 1.45;
    }
    .bc-plugin-grid {
      display: grid;
      grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
      gap: 10px;
    }
    .bc-plugin-card {
      background: #2b2d31;
      border: 1px solid rgba(255, 255, 255, 0.04);
      border-radius: 6px;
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
    .bc-plugin-name {
      font-weight: 600;
      font-size: 14px;
      color: #f2f3f5;
    }
    .bc-plugin-cat {
      font-size: 10px;
      font-weight: 600;
      padding: 2px 6px;
      border-radius: 3px;
      background: #1e1f22;
      color: #b5bac1;
      margin-left: 6px;
    }
    .bc-plugin-desc {
      font-size: 12px;
      color: #b5bac1;
      line-height: 1.4;
    }
    .bc-row {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 16px;
      padding: 12px 0;
      border-bottom: 1px solid rgba(255, 255, 255, 0.06);
    }
    .bc-row:last-of-type { border-bottom: none; }
    .bc-row-title {
      font-size: 14px;
      font-weight: 500;
      color: #f2f3f5;
    }
    .bc-row-sub {
      font-size: 12px;
      color: #b5bac1;
      margin-top: 3px;
      line-height: 1.4;
    }
    /* Native Discord Toggle Switch */
    .bc-switch {
      position: relative;
      width: 40px;
      height: 24px;
      flex-shrink: 0;
      display: inline-block;
    }
    .bc-switch input {
      opacity: 0;
      width: 0;
      height: 0;
      position: absolute;
    }
    .bc-slider {
      position: absolute;
      inset: 0;
      background: #80848e;
      border-radius: 14px;
      transition: background 140ms ease;
      cursor: pointer;
    }
    .bc-slider::before {
      content: "";
      position: absolute;
      width: 18px;
      height: 18px;
      left: 3px;
      top: 3px;
      background: #fff;
      border-radius: 50%;
      transition: transform 140ms ease;
    }
    .bc-switch input:checked + .bc-slider {
      background: #23a55a;
    }
    .bc-switch input:checked + .bc-slider::before {
      transform: translateX(16px);
    }
    .bc-select {
      background: #1e1f22;
      color: #dbdee1;
      border: 1px solid rgba(255, 255, 255, 0.08);
      border-radius: 4px;
      padding: 6px 10px;
      font-family: inherit;
      font-size: 13px;
      cursor: pointer;
    }
    .bc-btn-primary {
      background: #5865f2;
      border: none;
      border-radius: 4px;
      color: #fff;
      padding: 8px 16px;
      font-family: inherit;
      font-size: 13px;
      font-weight: 500;
      cursor: pointer;
      transition: background 100ms ease;
    }
    .bc-btn-primary:hover { background: #4752c4; }
    .bc-btn-secondary {
      background: #4e5058;
      border: none;
      border-radius: 4px;
      color: #fff;
      padding: 8px 14px;
      font-family: inherit;
      font-size: 13px;
      font-weight: 500;
      cursor: pointer;
      transition: background 100ms ease;
    }
    .bc-btn-secondary:hover { background: #6d6f78; }
    .bc-btn-danger {
      background: transparent;
      border: 1px solid #da373c;
      border-radius: 4px;
      color: #f23f42;
      padding: 6px 12px;
      font-family: inherit;
      font-size: 12px;
      font-weight: 500;
      cursor: pointer;
    }
    .bc-btn-danger:hover {
      background: #da373c;
      color: #fff;
    }
    .bc-css-editor {
      width: 100%;
      min-height: 280px;
      background: #1e1f22;
      color: #dbdee1;
      border: 1px solid rgba(255, 255, 255, 0.08);
      border-radius: 6px;
      padding: 12px;
      font-family: Consolas, "Cascadia Code", monospace;
      font-size: 12px;
      resize: vertical;
      outline: none;
    }
    .bc-css-editor:focus { border-color: #5865f2; }
    #buffcord-call-timer {
      margin-left: 6px;
      font-family: Consolas, monospace;
      font-size: 11px;
      font-weight: 600;
      color: #23a55a;
    }

    /* Call-Safe Game Mode Strip: collapses heavy chat paint while keeping WebRTC alive */
    html.buffcord-call-strip [class*="chatContent"],
    html.buffcord-call-strip [class*="membersWrap"] {
      visibility: hidden !important;
      contain: strict !important;
    }

    /* Mobile / Android responsive layout (active ONLY on narrow screens < 768px) */
    #bc-drawer-btn { display: none; }
    @media (max-width: 767px) {
      html.bc-mobile #bc-drawer-btn { display: inline-flex; }
      html.bc-mobile #bc-top-left { left: 6px; gap: 2px; }
      html.bc-mobile #bc-top-right { right: 8px; }
      html.bc-mobile #bc-cur-name { max-width: 74px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

      /* Slide-out server + channel sidebar on phones so chat gets 100% screen width */
      html.bc-mobile:not(.bc-drawer-open) nav[aria-label*="Servers"],
      html.bc-mobile:not(.bc-drawer-open) [class*="content_"] > [class*="sidebar_"] {
        display: none !important;
      }
      html.bc-mobile.bc-drawer-open [class*="chat_"],
      html.bc-mobile.bc-drawer-open [class*="chatContent_"] {
        display: none !important;
      }
      html.bc-mobile.bc-drawer-open [class*="content_"] > [class*="sidebar_"] {
        flex: 1 1 auto !important;
        width: auto !important;
        max-width: none !important;
      }
      html.bc-mobile [class*="membersWrap_"] {
        display: none !important;
      }

      /* Responsive BuffCord Settings Modal on narrow mobile viewports */
      #buffcord-modal {
        width: 96vw;
        height: 90vh;
        flex-direction: column;
      }
      .bc-sidebar {
        width: 100%;
        padding: 10px 10px 8px;
        flex-direction: row;
        align-items: center;
        overflow-x: auto;
        gap: 4px;
        border-bottom: 1px solid rgba(255, 255, 255, 0.06);
      }
      .bc-sidebar-cat,
      .bc-sidebar-foot {
        display: none;
      }
      .bc-tab {
        white-space: nowrap;
        padding: 6px 10px;
        font-size: 13px;
      }
      .bc-content-head {
        padding: 12px 16px 10px;
      }
      .bc-modal-body {
        padding: 14px 16px 20px;
      }
      .bc-plugin-grid {
        grid-template-columns: 1fr;
      }
    }
  `;

  // 100% feature-safe performance CSS (never hides or breaks profile cards, popouts, or Quests!)
  const MEMORY_SAVER_CSS = `
    li[id^="chat-messages-"] {
      contain: layout style;
    }
    a[href^="/channels/"] {
      transition: none !important;
    }
  `;

  // Opt-in only (OFF by default) — strictly avoids profile cards, popouts, and Quests
  const HIDE_NITRO_UPSELLS_CSS = `
    a[href="/store"],
    [data-list-item-id*="nitro"],
    button[aria-label*="Send a gift" i] {
      display: none !important;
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
      "buffcord-memsaver-css",
      isPluginOn("memory_saver") ? MEMORY_SAVER_CSS : ""
    );
    ensureStyle(
      "buffcord-nitro-css",
      isPluginOn("hide_nitro_upsells") ? HIDE_NITRO_UPSELLS_CSS : ""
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
  // 7. Safe Lightweight Maintenance (MemorySaver + CallTimer + NoReplyMention)
  // ---------------------------------------------------------------------------
  let callStartTime = null;

  function runLightweightMaintenance() {
    syncCallState();

    if (isPluginOn("memory_saver")) {
      try {
        const scroller = document.querySelector('[data-list-id="chat-messages"]');
        if (scroller) {
          const items = scroller.querySelectorAll('li[id^="chat-messages-"]');
          if (items.length > 220) {
            const removeCount = items.length - 180;
            for (let i = 0; i < removeCount; i++) {
              items[i].remove();
            }
          }
        }
        // Only apply async decoding to chat message attachments (never touch popout/profile assets)
        if (scroller) {
          scroller.querySelectorAll("img:not([data-bc-dec])").forEach((img) => {
            img.setAttribute("data-bc-dec", "1");
            img.decoding = "async";
          });
        }
      } catch (_) {}
    }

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
  // 8. Native Discord Topbar Controls, Account Menu & Discord-Style Settings
  // ---------------------------------------------------------------------------
  let activeModalTab = "plugins";

  function esc(str) {
    return String(str || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function updateCallBadge(inCall) {
    const badge = document.getElementById("bc-call-badge");
    if (badge) badge.style.display = inCall ? "inline-flex" : "none";
  }

  function updateRamDisplay(totalMb, hostMb, wvMb, procs) {
    const el = document.getElementById("bc-ram-pill");
    if (!el) return;
    el.textContent = totalMb + " MB";
    const engineLabel = window.__BUFFCORD_ANDROID__ ? "WebView" : "WebView2";
    el.title =
      "Total RAM: " +
      totalMb +
      " MB (Host: " +
      hostMb +
      " MB, " +
      engineLabel +
      ": " +
      wvMb +
      " MB across " +
      procs +
      " process" +
      (procs === 1 ? "" : "es") +
      ")";
  }

  const SVG_MENU =
    '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M4 6H20M4 12H20M4 18H20" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>';
  const SVG_CHEVRON =
    '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M6 9L12 15L18 9" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  const SVG_POWER =
    '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M12 3V12M18.36 6.64A9 9 0 1 1 5.64 6.64" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>';
  const SVG_SLIDERS =
    '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M4 7H20M4 17H20M9 4V10M15 14V20" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>';
  const SVG_CLOSE =
    '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M18 6L6 18M6 6L18 18" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/></svg>';
  const SVG_CHECK =
    '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M5 13L9 17L19 7" stroke="#23a55a" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  const SVG_PLUS =
    '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M12 5V19M5 12H19" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/></svg>';
  const SVG_USERS =
    '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M16 21V19C16 16.8 14.2 15 12 15H6C3.8 15 2 16.8 2 19V21M9 11A4 4 0 1 0 9 3A4 4 0 0 0 9 11ZM22 21V19C22 17.1 20.7 15.5 19 15.1M16 3.1A4 4 0 0 1 16 10.9" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';

  function syncMobileMode() {
    const mobile = !!window.__BUFFCORD_ANDROID__ || window.innerWidth < 768;
    document.documentElement.classList.toggle("bc-mobile", mobile);
    if (!mobile) {
      document.documentElement.classList.remove("bc-drawer-open");
    }
  }

  function mountBuffCordChrome() {
    if (!document.body) return;
    if (document.getElementById("bc-top-left")) return;
    syncMobileMode();

    const topLeft = document.createElement("div");
    topLeft.id = "bc-top-left";
    topLeft.innerHTML = `
      <button class="bc-nav-icon-btn" id="bc-drawer-btn" title="Toggle channels & servers">
        ${SVG_MENU}
      </button>
      <button class="bc-nav-btn" id="bc-acc-trigger" title="Switch or add Discord accounts">
        <span class="bc-avatar-mini" id="bc-cur-avatar">?</span>
        <span id="bc-cur-name">Accounts</span>
        ${SVG_CHEVRON}
      </button>
      <span class="bc-ram-readout" id="bc-ram-pill" title="Live BuffCord total RAM">-- MB</span>
    `;
    document.body.appendChild(topLeft);

    const topRight = document.createElement("div");
    topRight.id = "bc-top-right";
    topRight.innerHTML = `
      <span class="bc-call-chip" id="bc-call-badge"><span class="bc-call-dot"></span>Call-Safe</span>
      <button class="bc-nav-icon-btn" id="bc-hibernate-btn" title="Strip to Game Mode now">
        ${SVG_POWER}
      </button>
      <button class="bc-nav-icon-btn" id="bc-settings-btn" title="BuffCord Settings (Ctrl+Shift+B)">
        ${SVG_SLIDERS}
      </button>
    `;
    document.body.appendChild(topRight);

    const accMenu = document.createElement("div");
    accMenu.id = "buffcord-acc-menu";
    document.body.appendChild(accMenu);

    const backdrop = document.createElement("div");
    backdrop.id = "buffcord-modal-backdrop";
    backdrop.innerHTML = `
      <div id="buffcord-modal">
        <div class="bc-sidebar">
          <div class="bc-sidebar-cat">BuffCord</div>
          <button class="bc-tab active" data-tab="plugins">Plugins</button>
          <button class="bc-tab" data-tab="gamemode">Game Mode</button>
          <button class="bc-tab" data-tab="accounts">Accounts</button>
          <button class="bc-tab" data-tab="quickcss">QuickCSS</button>
          <button class="bc-tab" data-tab="about">About</button>
          <div class="bc-sidebar-foot">
            <div>BuffCord v<span id="bc-ver-label">2.2.0</span></div>
            <div>Made by Buffer</div>
          </div>
        </div>
        <div class="bc-content-wrap">
          <div class="bc-content-head">
            <div class="bc-content-title" id="bc-modal-title">Plugins</div>
            <button class="bc-esc-wrap" id="bc-modal-close" title="Close (Esc)">
              <span class="bc-esc-circle">${SVG_CLOSE}</span>
              <span class="bc-esc-label">ESC</span>
            </button>
          </div>
          <div class="bc-modal-body" id="bc-modal-body"></div>
        </div>
      </div>
    `;
    document.body.appendChild(backdrop);

    document.getElementById("bc-drawer-btn").addEventListener("click", (e) => {
      e.stopPropagation();
      document.documentElement.classList.toggle("bc-drawer-open");
    });

    // Auto-close mobile sidebar drawer when a channel or DM link is tapped
    document.addEventListener(
      "click",
      (e) => {
        if (!document.documentElement.classList.contains("bc-drawer-open")) return;
        const ch = e.target && e.target.closest ? e.target.closest('a[href^="/channels/"]') : null;
        if (ch) {
          document.documentElement.classList.remove("bc-drawer-open");
        }
      },
      true
    );

    // Swipe right from left edge to open sidebar drawer, swipe left to close on mobile
    let swipeStartX = null;
    let swipeStartY = null;
    document.addEventListener(
      "touchstart",
      (e) => {
        if (!document.documentElement.classList.contains("bc-mobile") || e.touches.length !== 1) return;
        swipeStartX = e.touches[0].clientX;
        swipeStartY = e.touches[0].clientY;
      },
      { passive: true }
    );
    document.addEventListener(
      "touchend",
      (e) => {
        if (swipeStartX === null || e.changedTouches.length !== 1) return;
        const dx = e.changedTouches[0].clientX - swipeStartX;
        const dy = Math.abs(e.changedTouches[0].clientY - swipeStartY);
        if (dy < 60) {
          if (swipeStartX < 36 && dx > 60) {
            document.documentElement.classList.add("bc-drawer-open");
          } else if (dx < -60 && document.documentElement.classList.contains("bc-drawer-open")) {
            document.documentElement.classList.remove("bc-drawer-open");
          }
        }
        swipeStartX = null;
        swipeStartY = null;
      },
      { passive: true }
    );

    window.addEventListener("resize", syncMobileMode);

    document.getElementById("bc-acc-trigger").addEventListener("click", (e) => {
      e.stopPropagation();
      accMenu.classList.toggle("open");
      renderAccountMenu();
    });

    document.addEventListener("click", (e) => {
      const trig = document.getElementById("bc-acc-trigger");
      if (!accMenu.contains(e.target) && (!trig || !trig.contains(e.target))) {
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

    window.addEventListener("keydown", (e) => {
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "b") {
        e.preventDefault();
        if (backdrop.classList.contains("open")) {
          backdrop.classList.remove("open");
        } else {
          openSettingsModal();
        }
      } else if (e.key === "Escape" && backdrop.classList.contains("open")) {
        backdrop.classList.remove("open");
      }
    });

    document.addEventListener("fullscreenchange", () => {
      document.documentElement.classList.toggle("bc-fullscreen", !!document.fullscreenElement);
    });

    renderTopBar();
  }

  function renderTopBar() {
    if (state.ram) {
      updateRamDisplay(
        state.ram.total_mb || 0,
        state.ram.host_mb || 0,
        state.ram.webview_mb || 0,
        state.ram.process_count || 1
      );
    }
    const ver = document.getElementById("bc-ver-label");
    if (ver) ver.textContent = state.version || "2.1.0";

    const active = (state.accounts || []).find((a) => a.is_active);
    const nameEl = document.getElementById("bc-cur-name");
    const avEl = document.getElementById("bc-cur-avatar");
    if (nameEl && avEl) {
      if (active) {
        nameEl.textContent = active.display_name || active.username;
        if (active.avatar_url) {
          avEl.innerHTML = `<img src="${esc(active.avatar_url)}" alt="">`;
        } else {
          avEl.textContent = (active.display_name || active.username || "?")[0].toUpperCase();
        }
      } else {
        nameEl.textContent = "Sign In";
        avEl.textContent = "+";
      }
    }
    updateCallBadge(lastReportedInCall || state.in_call);
  }

  function renderAccountMenu() {
    const menu = document.getElementById("buffcord-acc-menu");
    if (!menu) return;
    const accounts = state.accounts || [];
    let html = `<div class="bc-menu-head">Switch Account</div>`;
    if (!accounts.length) {
      html += `<div style="padding:6px 8px;font-size:12px;color:#949ba4;">Sign in to save your first account.</div>`;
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
                <div class="bc-acc-dn">${esc(acc.display_name)} ${acc.is_active ? SVG_CHECK : ""}</div>
                <div class="bc-acc-un">@${esc(acc.username)}</div>
              </div>
            </div>
            <button class="bc-del" data-del="${esc(acc.profile_id)}" title="Remove Account">${SVG_CLOSE}</button>
          </div>
        `;
      }
    }
    html += `
      <div class="bc-sep"></div>
      <button class="bc-menu-action" id="bc-menu-add">${SVG_PLUS}<span>Add Discord Account</span></button>
      <button class="bc-menu-action" id="bc-menu-launcher">${SVG_USERS}<span>Manage Accounts</span></button>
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

  const TAB_TITLES = {
    plugins: "Plugins",
    gamemode: "Game Mode",
    accounts: "Accounts",
    quickcss: "QuickCSS",
    about: "About BuffCord",
  };

  function renderModalTab() {
    const titleEl = document.getElementById("bc-modal-title");
    if (titleEl) titleEl.textContent = TAB_TITLES[activeModalTab] || "Settings";
    const body = document.getElementById("bc-modal-body");
    if (!body) return;

    if (activeModalTab === "plugins") {
      const catalog = state.plugin_catalog || [];
      body.innerHTML = `
        <div class="bc-section-desc">
          Vencord-inspired modular plugins built natively into BuffCord. Every Discord feature including Quests, profile cards, and screen share stays intact.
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
                    <label class="bc-switch">
                      <input type="checkbox" data-plugin="${esc(p.id)}" ${checked}>
                      <span class="bc-slider"></span>
                    </label>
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
      const soundStatus = state.has_cached_discord_ping
        ? "Official Discord ping sound cached"
        : "Using Discord-style fallback (syncing official asset)";
      body.innerHTML = `
        <div class="bc-row">
          <div>
            <div class="bc-row-title">Auto-Strip on Tab-Out</div>
            <div class="bc-row-sub">Suspends rendering to 0% CPU/GPU and trims physical RAM across BuffCord and WebView2 when switching to a game.</div>
          </div>
          <label class="bc-switch">
            <input type="checkbox" id="gm-auto" ${gm.auto_hibernate ? "checked" : ""}>
            <span class="bc-slider"></span>
          </label>
        </div>
        <div class="bc-row">
          <div>
            <div class="bc-row-title">Instant Resume (0.01s Restore)</div>
            <div class="bc-row-sub">Uses WebView2 suspend and full working-set trim so returning to BuffCord is instant with zero reload. Turn off to destroy WebView2 completely.</div>
          </div>
          <label class="bc-switch">
            <input type="checkbox" id="gm-instant" ${gm.instant_resume !== false ? "checked" : ""}>
            <span class="bc-slider"></span>
          </label>
        </div>
        <div class="bc-row">
          <div>
            <div class="bc-row-title">Tab-Out Strip Delay</div>
            <div class="bc-row-sub">Wait time after losing window focus before entering Game Mode.</div>
          </div>
          <select class="bc-select" id="gm-delay">
            <option value="0" ${gm.hibernate_delay_ms === 0 ? "selected" : ""}>Instant (0s)</option>
            <option value="1500" ${gm.hibernate_delay_ms === 1500 ? "selected" : ""}>1.5 seconds</option>
            <option value="3000" ${gm.hibernate_delay_ms === 3000 ? "selected" : ""}>3 seconds</option>
            <option value="5000" ${gm.hibernate_delay_ms === 5000 ? "selected" : ""}>5 seconds</option>
          </select>
        </div>
        <div class="bc-row">
          <div>
            <div class="bc-row-title">Close Button Minimizes to Tray</div>
            <div class="bc-row-sub">Keeps BuffCord stripped in the Windows system tray listening for pings.</div>
          </div>
          <label class="bc-switch">
            <input type="checkbox" id="gm-tray" ${gm.close_to_tray ? "checked" : ""}>
            <span class="bc-slider"></span>
          </label>
        </div>
        <div class="bc-row">
          <div>
            <div class="bc-row-title">Default Discord Ping Sound</div>
            <div class="bc-row-sub">${esc(soundStatus)}</div>
          </div>
          <label class="bc-switch">
            <input type="checkbox" id="gm-sound" ${gm.play_ping_sound ? "checked" : ""}>
            <span class="bc-slider"></span>
          </label>
        </div>
        <div class="bc-row">
          <div>
            <div class="bc-row-title">Windows Toast Notification on Ping</div>
            <div class="bc-row-sub">Shows who pinged you and a message preview while stripped.</div>
          </div>
          <label class="bc-switch">
            <input type="checkbox" id="gm-toast" ${gm.show_toast_notifications ? "checked" : ""}>
            <span class="bc-slider"></span>
          </label>
        </div>
        <div class="bc-row">
          <div>
            <div class="bc-row-title">Alert on @everyone / @here</div>
            <div class="bc-row-sub">Triggers Game Mode ping notifications for channel-wide mentions.</div>
          </div>
          <label class="bc-switch">
            <input type="checkbox" id="gm-everyone" ${gm.alert_on_everyone ? "checked" : ""}>
            <span class="bc-slider"></span>
          </label>
        </div>
        <div class="bc-row">
          <div>
            <div class="bc-row-title">Flash Taskbar on Ping</div>
            <div class="bc-row-sub">Highlights BuffCord on the Windows taskbar when a ping arrives.</div>
          </div>
          <label class="bc-switch">
            <input type="checkbox" id="gm-flash" ${gm.flash_taskbar_on_ping ? "checked" : ""}>
            <span class="bc-slider"></span>
          </label>
        </div>
        <div style="display:flex;gap:10px;margin-top:16px;">
          <button class="bc-btn-primary" id="gm-save">Save Changes</button>
          <button class="bc-btn-secondary" id="gm-test">Test Ping Sound</button>
        </div>
      `;

      document.getElementById("gm-save").addEventListener("click", () => {
        sendIpc({
          type: "update_game_mode",
          auto_hibernate: document.getElementById("gm-auto").checked,
          instant_resume: document.getElementById("gm-instant").checked,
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
        <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;gap:12px;">
          <span class="bc-section-desc" style="margin:0;">Isolated WebView2 profiles with Windows DPAPI-encrypted ping tokens.</span>
          <button class="bc-btn-primary" id="modal-add-acc">Add Account</button>
        </div>
        ${
          accounts.length
            ? accounts
                .map(
                  (acc) => `
                <div class="bc-row">
                  <div>
                    <div class="bc-row-title">${esc(acc.display_name)} ${acc.is_active ? "(Active)" : ""}</div>
                    <div class="bc-row-sub">@${esc(acc.username)} &middot; ${acc.has_ping_daemon_ready ? "Ping daemon ready" : "Syncing session"}</div>
                  </div>
                  <div style="display:flex;gap:8px;">
                    ${
                      acc.is_active
                        ? ""
                        : `<button class="bc-btn-primary" data-mswitch="${esc(acc.profile_id)}">Switch</button>`
                    }
                    <button class="bc-btn-danger" data-mdel="${esc(acc.profile_id)}">Remove</button>
                  </div>
                </div>
              `
                )
                .join("")
            : `<div class="bc-section-desc">No saved accounts yet. Sign into Discord or click Add Account.</div>`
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
        <div class="bc-section-desc">
          Vencord-style QuickCSS. Changes apply immediately with zero overhead.
        </div>
        <textarea class="bc-css-editor" id="bc-css-input" placeholder="/* Custom CSS */">${esc(
          (state.config && state.config.quick_css) || ""
        )}</textarea>
        <div style="margin-top:12px;">
          <button class="bc-btn-primary" id="bc-css-save">Apply &amp; Save</button>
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

    const r = state.ram || { total_mb: 0, host_mb: 0, webview_mb: 0, process_count: 1 };
    const platformName = window.__BUFFCORD_ANDROID__ ? "Android" : "Windows";
    body.innerHTML = `
      <div style="line-height:1.65;font-size:13px;color:#dbdee1;">
        <div style="font-size:16px;font-weight:700;color:#f2f3f5;margin-bottom:8px;">BuffCord v${esc(state.version)} (${platformName}) by Buffer</div>
        <p>Pure-Rust Discord client built for ultra-fast channel loading, low memory usage, and instant Game Mode suspend/resume across Windows and Android.</p>
        <p style="margin-top:8px;color:#b5bac1;">Current total footprint: <strong>${r.total_mb} MB</strong> (Host: ${r.host_mb} MB, WebView: ${r.webview_mb} MB across ${r.process_count} process${r.process_count === 1 ? "" : "es"}).</p>
        <p style="margin-top:8px;color:#b5bac1;">Inspired by <a href="https://github.com/Vendicated/Vencord" target="_blank" style="color:#00a8fc;text-decoration:none;">Vencord</a>.</p>
      </div>
    `;
  }

  // Android hardware / gesture Back button handler
  window.__buffcordHandleBack = function () {
    const backdrop = document.getElementById("buffcord-modal-backdrop");
    if (backdrop && backdrop.classList.contains("open")) {
      backdrop.classList.remove("open");
      return "handled";
    }
    const menu = document.getElementById("buffcord-acc-menu");
    if (menu && menu.classList.contains("open")) {
      menu.classList.remove("open");
      return "handled";
    }
    if (document.documentElement.classList.contains("bc-drawer-open")) {
      document.documentElement.classList.remove("bc-drawer-open");
      return "handled";
    }
    return "unhandled";
  };

  // ---------------------------------------------------------------------------
  // 9. Rust -> JS Callbacks (Instant Suspend / Instant Resume / Live RAM)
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
    if (!state.has_cached_discord_ping) {
      setTimeout(captureOfficialDiscordPing, 2500);
    }
  };

  window.__buffcordUpdateRam = function (totalMb, hostMb, wvMb, procs) {
    state.ram = {
      total_mb: totalMb,
      host_mb: hostMb,
      webview_mb: wvMb,
      process_count: procs,
    };
    updateRamDisplay(totalMb, hostMb, wvMb, procs);
  };

  window.__buffcordPrepareSuspend = function () {
    // Pause autoplay media loops cleanly before Chromium TrySuspend
    try {
      document.querySelectorAll("video").forEach((v) => {
        if (!v.paused && !v.srcObject) {
          v.setAttribute("data-bc-paused", "1");
          v.pause();
        }
      });
    } catch (_) {}
  };

  window.__buffcordOnResume = function (pingPath) {
    try {
      document.querySelectorAll("video[data-bc-paused]").forEach((v) => {
        v.removeAttribute("data-bc-paused");
        v.play().catch(() => {});
      });
    } catch (_) {}

    // Instant in-page SPA channel jump if a ping arrived while suspended (zero page reload!)
    if (pingPath && typeof pingPath === "string" && location.pathname !== pingPath) {
      try {
        const directLink = document.querySelector('a[href="' + pingPath + '"]');
        if (directLink) {
          directLink.click();
          return;
        }
        window.history.pushState(null, "", pingPath);
        window.dispatchEvent(new PopStateEvent("popstate"));
      } catch (_) {}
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

  // Lightweight maintenance tick (RAM updates come directly from Rust every 2s via __buffcordUpdateRam)
  setInterval(() => {
    if (!document.getElementById("bc-top-left") && document.body) {
      mountBuffCordChrome();
    }
    runLightweightMaintenance();
  }, 1500);
})();
