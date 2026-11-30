/*
 * Minimal script injected ONLY into BuffCord's on-demand Voice/Video/ScreenShare Call Window
 * or optional Captcha Login popup. Never loaded during normal pure-Rust BuffCord usage!
 */
(function () {
  "use strict";
  if (window.__BUFFCORD_CALL_INIT__) return;
  window.__BUFFCORD_CALL_INIT__ = true;

  function sendIpc(obj) {
    try {
      if (window.ipc && typeof window.ipc.postMessage === "function") {
        window.ipc.postMessage(JSON.stringify(obj));
      }
    } catch (_) {}
  }

  // Capture auth token automatically during Captcha Login popup
  const origFetch = window.fetch.bind(window);
  window.fetch = function (input, init) {
    try {
      const url = typeof input === "string" ? input : input && input.url ? input.url : "";
      if (/discord\.com\/api\//i.test(url) && init && init.headers) {
        let auth = null;
        if (init.headers instanceof Headers) {
          auth = init.headers.get("Authorization") || init.headers.get("authorization");
        } else if (typeof init.headers === "object") {
          auth = init.headers.Authorization || init.headers.authorization;
        }
        if (auth && auth.length >= 20) {
          sendIpc({ type: "token_captured", token: auth.replace(/^"|"$/g, "") });
        }
      }
    } catch (_) {}
    return origFetch(input, init);
  };

  const origSetHeader = XMLHttpRequest.prototype.setRequestHeader;
  XMLHttpRequest.prototype.setRequestHeader = function (name, value) {
    if (String(name).toLowerCase() === "authorization" && value && String(value).length >= 20) {
      sendIpc({ type: "token_captured", token: String(value).replace(/^"|"$/g, "") });
    }
    return origSetHeader.apply(this, arguments);
  };

  // Vencord-inspired WebScreenShareFixes (80 Mbps video bitrate + Opus stereo + srcObject leak fix)
  function addFmtpParams(sdp, codecRegex, params) {
    const payloads = new Set();
    for (const line of sdp.split(/\r?\n/)) {
      const m = line.match(/^a=rtpmap:(\d+) ([^/]+)\//);
      if (m && codecRegex.test(m[2])) payloads.add(m[1]);
    }
    if (!payloads.size) return sdp;
    return sdp
      .split(/\r?\n/)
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
    const OrigPC = window.RTCPeerConnection;
    window.RTCPeerConnection = function (...args) {
      const pc = new OrigPC(...args);
      const origSetRemote = pc.setRemoteDescription.bind(pc);
      pc.setRemoteDescription = function (desc) {
        try {
          if (desc && desc.sdp) {
            let sdp = desc.sdp.replace(/x-google-max-bitrate=\d+/g, "x-google-max-bitrate=80000");
            sdp = addFmtpParams(sdp, /^(H264|H265|VP8|VP9|AV1)$/i, {
              "x-google-start-bitrate": "2500",
            });
            if (/^m=video /m.test(sdp)) {
              sdp = addFmtpParams(sdp, /^opus$/i, { stereo: "1", "sprop-stereo": "1" });
            }
            desc = new RTCSessionDescription({ type: desc.type, sdp });
          }
        } catch (_) {}
        return origSetRemote(desc);
      };
      return pc;
    };
    window.RTCPeerConnection.prototype = OrigPC.prototype;
    Object.setPrototypeOf(window.RTCPeerConnection, OrigPC);
  }

  try {
    const origRemoveAttr = HTMLMediaElement.prototype.removeAttribute;
    HTMLMediaElement.prototype.removeAttribute = function (name) {
      if (name === "srcObject") {
        try {
          this.pause();
          this.srcObject = null;
        } catch (_) {}
        return;
      }
      return origRemoveAttr.apply(this, arguments);
    };
  } catch (_) {}
})();
