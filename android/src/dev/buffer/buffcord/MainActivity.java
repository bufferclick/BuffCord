package dev.buffer.buffcord;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Debug;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.JavascriptInterface;
import android.webkit.PermissionRequest;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebStorage;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;

import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/**
 * Thin pure-Android host shell for BuffCord (made by Buffer).
 * All account storage, config, plugin catalog, Discord Gateway ping daemon,
 * audio caching, and IPC state live inside pure Rust (libbuffcord.so).
 */
public final class MainActivity extends Activity {
    private static final String TAG = "BuffCordActivity";
    private static final String DISCORD_APP_URL = "https://discord.com/app";
    private static final String DISCORD_LOGIN_URL = "https://discord.com/login";
    private static final String WELCOME_ORIGIN = "https://buffcord.local/";

    // Clean Chromium desktop UA prevents Discord's mobile browser redirect/nag gate,
    // while BuffCord's mobile CSS (html.bc-mobile) adapts the layout natively for phones.
    private static final String CHROMIUM_UA =
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

    private static final int REQ_NOTIFICATIONS = 101;
    private static final int REQ_WEBRTC_PERMS = 102;
    private static final int REQ_FILE_CHOOSER = 103;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private WebView webView;
    private String injectJsScript = "";
    private String welcomeHtml = "";

    private volatile boolean isOnWelcome = false;
    private volatile boolean isStripped = false;
    private volatile boolean isInCallSafe = false;
    private volatile String pendingInjectToken = null;
    private volatile String pendingPingPath = null;
    private volatile String lastDiscordUrl = DISCORD_APP_URL;

    private PermissionRequest pendingWebRtcRequest = null;
    private ValueCallback<Uri[]> pendingFileCallback = null;

    private final Runnable ramTicker = new Runnable() {
        @Override
        public void run() {
            if (!isStripped && webView != null) {
                pushLiveRamToWebView();
                mainHandler.postDelayed(this, 2000L);
            }
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        // Initialize pure-Rust core before building WebView
        String bootJson = NativeBridge.initRustCore(this);
        welcomeHtml = NativeBridge.nativeGetWelcomeHtml();
        injectJsScript = NativeBridge.nativeGetInjectJs();

        // Request Android 13+ notification permission once so Game Mode ping notifications work
        if (Build.VERSION.SDK_INT >= 33
            && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] { Manifest.permission.POST_NOTIFICATIONS }, REQ_NOTIFICATIONS);
        }

        // Capture any notification ping path passed at launch
        if (getIntent() != null) {
            String path = getIntent().getStringExtra(NativeBridge.EXTRA_PING_PATH);
            if (path != null && !path.isEmpty()) {
                pendingPingPath = path;
            }
        }

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.parseColor("#1E1F22"));
        setContentView(root);

        webView = createConfiguredWebView();
        root.addView(
            webView,
            new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        );

        // Decide whether to open the Welcome / Account Launcher or straight into Discord
        try {
            JSONObject boot = new JSONObject(bootJson);
            String mode = boot.optString("mode", "launcher");
            if ("discord".equals(mode)) {
                String url = boot.optString("url", DISCORD_APP_URL);
                String token = boot.isNull("token") ? null : boot.optString("token", null);
                if (token != null && !token.isEmpty()) {
                    pendingInjectToken = token;
                }
                openDiscordUrl(url, false);
            } else {
                showWelcomeScreen();
            }
        } catch (Throwable t) {
            Log.w(TAG, "Failed parsing boot JSON, opening welcome screen", t);
            showWelcomeScreen();
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (intent != null) {
            String path = intent.getStringExtra(NativeBridge.EXTRA_PING_PATH);
            if (path != null && !path.isEmpty()) {
                pendingPingPath = path;
            }
        }
    }

    @SuppressLint({ "SetJavaScriptEnabled", "AddJavascriptInterface" })
    private WebView createConfiguredWebView() {
        WebView wv = new WebView(this);
        wv.setBackgroundColor(Color.parseColor("#1E1F22"));
        wv.setLayerType(View.LAYER_TYPE_HARDWARE, null);
        wv.setOverScrollMode(View.OVER_SCROLL_NEVER);

        WebSettings settings = wv.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setDatabaseEnabled(true);
        settings.setMediaPlaybackRequiresUserGesture(false);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(true);
        settings.setCacheMode(WebSettings.LOAD_DEFAULT);
        settings.setUseWideViewPort(true);
        settings.setLoadWithOverviewMode(true);
        settings.setSupportZoom(false);
        settings.setBuiltInZoomControls(false);
        settings.setDisplayZoomControls(false);
        settings.setUserAgentString(CHROMIUM_UA);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            settings.setSafeBrowsingEnabled(false);
        }

        CookieManager cookies = CookieManager.getInstance();
        cookies.setAcceptCookie(true);
        cookies.setAcceptThirdPartyCookies(wv, true);

        wv.addJavascriptInterface(new AndroidIpcBridge(), "__BuffCordAndroid");

        wv.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri uri = request.getUrl();
                if (uri == null) {
                    return false;
                }
                String host = uri.getHost();
                if (host == null) {
                    return false;
                }
                String lower = host.toLowerCase();
                boolean keepInApp =
                    lower.equals("discord.com")
                    || lower.endsWith(".discord.com")
                    || lower.equals("discordapp.com")
                    || lower.endsWith(".discordapp.com")
                    || lower.equals("discord.gg")
                    || lower.equals("buffcord.local")
                    || lower.endsWith(".hcaptcha.com")
                    || lower.equals("hcaptcha.com")
                    || lower.endsWith(".cloudflare.com")
                    || lower.equals("accounts.google.com");
                if (keepInApp) {
                    return false;
                }
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, uri));
                } catch (Throwable ignored) {}
                return true;
            }

            @Override
            public void onPageStarted(WebView view, String url, Bitmap favicon) {
                super.onPageStarted(view, url, favicon);
                if (url == null) {
                    return;
                }
                if (url.startsWith(WELCOME_ORIGIN)) {
                    isOnWelcome = true;
                    installAndroidIpcShim(view);
                    return;
                }
                isOnWelcome = false;
                if (url.startsWith("https://discord.com") || url.startsWith("https://ptb.discord.com") || url.startsWith("https://canary.discord.com")) {
                    lastDiscordUrl = url;
                    // Inject saved account token early before Discord reads localStorage
                    String tok = pendingInjectToken;
                    if (tok != null && !tok.isEmpty()) {
                        String quoted = JSONObject.quote(tok);
                        view.evaluateJavascript(
                            "try{localStorage.setItem('token',JSON.stringify(" + quoted + "));}catch(_){}",
                            null
                        );
                    }
                    injectBuffCordEngine(view);
                }
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                super.onPageFinished(view, url);
                if (url == null) {
                    return;
                }
                if (url.startsWith(WELCOME_ORIGIN)) {
                    installAndroidIpcShim(view);
                    pushStateSnapshot();
                    return;
                }
                if (url.startsWith("https://discord.com")) {
                    lastDiscordUrl = url;
                    String tok = pendingInjectToken;
                    if (tok != null && !tok.isEmpty()) {
                        if (url.contains("/login")) {
                            // Ensure token is stored and jump cleanly into /channels/@me
                            String quoted = JSONObject.quote(tok);
                            pendingInjectToken = null;
                            view.evaluateJavascript(
                                "try{localStorage.setItem('token',JSON.stringify(" + quoted + "));"
                                    + "location.replace('https://discord.com/channels/@me');}catch(_){}",
                                null
                            );
                            return;
                        } else if (url.contains("/channels/")) {
                            pendingInjectToken = null;
                        }
                    }
                    injectBuffCordEngine(view);
                    pushStateSnapshot();
                    pushLiveRamToWebView();
                }
            }
        });

        wv.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onPermissionRequest(final PermissionRequest request) {
                mainHandler.post(() -> handleWebRtcPermissionRequest(request));
            }

            @Override
            public boolean onShowFileChooser(
                WebView webView,
                ValueCallback<Uri[]> filePathCallback,
                FileChooserParams fileChooserParams
            ) {
                if (pendingFileCallback != null) {
                    pendingFileCallback.onReceiveValue(null);
                }
                pendingFileCallback = filePathCallback;
                try {
                    Intent intent = fileChooserParams.createIntent();
                    startActivityForResult(intent, REQ_FILE_CHOOSER);
                    return true;
                } catch (Throwable t) {
                    try {
                        Intent fallback = new Intent(Intent.ACTION_GET_CONTENT);
                        fallback.addCategory(Intent.CATEGORY_OPENABLE);
                        fallback.setType("*/*");
                        startActivityForResult(fallback, REQ_FILE_CHOOSER);
                        return true;
                    } catch (Throwable t2) {
                        pendingFileCallback = null;
                        return false;
                    }
                }
            }
        });

        return wv;
    }

    private void handleWebRtcPermissionRequest(PermissionRequest request) {
        String[] resources = request.getResources();
        List<String> neededAndroidPerms = new ArrayList<>();
        for (String res : resources) {
            if (PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(res)
                && checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                    != PackageManager.PERMISSION_GRANTED) {
                neededAndroidPerms.add(Manifest.permission.RECORD_AUDIO);
            }
            if (PermissionRequest.RESOURCE_VIDEO_CAPTURE.equals(res)
                && checkSelfPermission(Manifest.permission.CAMERA)
                    != PackageManager.PERMISSION_GRANTED) {
                neededAndroidPerms.add(Manifest.permission.CAMERA);
            }
        }
        if (neededAndroidPerms.isEmpty()) {
            request.grant(resources);
        } else {
            pendingWebRtcRequest = request;
            requestPermissions(neededAndroidPerms.toArray(new String[0]), REQ_WEBRTC_PERMS);
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_WEBRTC_PERMS && pendingWebRtcRequest != null) {
            PermissionRequest req = pendingWebRtcRequest;
            pendingWebRtcRequest = null;
            List<String> granted = new ArrayList<>();
            for (String res : req.getResources()) {
                if (PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(res)) {
                    if (checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                        == PackageManager.PERMISSION_GRANTED) {
                        granted.add(res);
                    }
                } else if (PermissionRequest.RESOURCE_VIDEO_CAPTURE.equals(res)) {
                    if (checkSelfPermission(Manifest.permission.CAMERA)
                        == PackageManager.PERMISSION_GRANTED) {
                        granted.add(res);
                    }
                } else {
                    granted.add(res);
                }
            }
            if (!granted.isEmpty()) {
                req.grant(granted.toArray(new String[0]));
            } else {
                req.deny();
            }
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_FILE_CHOOSER && pendingFileCallback != null) {
            Uri[] result = WebChromeClient.FileChooserParams.parseResult(resultCode, data);
            pendingFileCallback.onReceiveValue(result);
            pendingFileCallback = null;
        }
    }

    private void installAndroidIpcShim(WebView view) {
        view.evaluateJavascript(
            "window.__BUFFCORD_ANDROID__=true;"
                + "if(!window.ipc||!window.ipc.__bcAndroid){"
                + "window.ipc={__bcAndroid:true,postMessage:function(m){window.__BuffCordAndroid.postMessage(String(m));}};"
                + "}",
            null
        );
    }

    private void injectBuffCordEngine(WebView view) {
        installAndroidIpcShim(view);
        if (injectJsScript != null && !injectJsScript.isEmpty()) {
            view.evaluateJavascript(injectJsScript, null);
        }
    }

    private void showWelcomeScreen() {
        isOnWelcome = true;
        if (webView != null) {
            webView.loadDataWithBaseURL(WELCOME_ORIGIN, welcomeHtml, "text/html", "UTF-8", null);
        }
    }

    private void openDiscordUrl(final String url, boolean clearSession) {
        isOnWelcome = false;
        if (webView == null) {
            return;
        }
        if (clearSession) {
            CookieManager.getInstance().removeAllCookies(ignored -> {
                CookieManager.getInstance().flush();
                WebStorage.getInstance().deleteAllData();
                if (webView != null) {
                    webView.clearCache(true);
                    webView.loadUrl(url);
                }
            });
            return;
        }
        webView.loadUrl(url);
    }

    private void pushStateSnapshot() {
        if (webView == null) {
            return;
        }
        String snapshot = NativeBridge.nativeGetStateJson();
        webView.evaluateJavascript(
            "window.__buffcordReceiveState && window.__buffcordReceiveState(" + snapshot + ");",
            null
        );
    }

    private void pushLiveRamToWebView() {
        if (webView == null) {
            return;
        }
        // Real Linux Proportional Set Size (KB) of BuffCord + Chromium WebView process
        long pssKb = Debug.getPss();
        long totalMb = Math.max(1L, pssKb / 1024L);
        long hostMb = totalMb;
        try {
            JSONObject r = new JSONObject(NativeBridge.nativeGetRamJson());
            long rustRss = r.optLong("host_mb", totalMb);
            if (rustRss > 0 && rustRss < totalMb) {
                hostMb = rustRss;
            }
        } catch (Throwable ignored) {}
        long wvMb = Math.max(0L, totalMb - hostMb);
        webView.evaluateJavascript(
            "window.__buffcordUpdateRam && window.__buffcordUpdateRam("
                + totalMb + "," + hostMb + "," + wvMb + ",1);",
            null
        );
    }

    private void enterGameModeStripNow() {
        if (isStripped) {
            return;
        }
        String currentUrl = webView != null && webView.getUrl() != null ? webView.getUrl() : lastDiscordUrl;
        String mode = NativeBridge.nativeEnterBackground(currentUrl);
        if ("strip".equals(mode)) {
            isStripped = true;
            isInCallSafe = false;
            mainHandler.removeCallbacks(ramTicker);
            if (webView != null) {
                webView.evaluateJavascript(
                    "window.__buffcordPrepareSuspend && window.__buffcordPrepareSuspend();",
                    null
                );
                webView.onPause();
                webView.pauseTimers();
                webView.clearCache(false);
            }
            PingDaemonService.start(this, "strip");
        } else if ("call_safe".equals(mode)) {
            isInCallSafe = true;
            mainHandler.removeCallbacks(ramTicker);
            if (webView != null) {
                webView.evaluateJavascript(
                    "window.__buffcordEnterCallSafeStrip && window.__buffcordEnterCallSafeStrip();",
                    null
                );
            }
            PingDaemonService.start(this, "call_safe");
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        if (!isChangingConfigurations() && !isOnWelcome) {
            enterGameModeStripNow();
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        PingDaemonService.stop(this);

        String rustPingPath = NativeBridge.nativeEnterForeground();
        String targetPing = pendingPingPath != null ? pendingPingPath : rustPingPath;
        pendingPingPath = null;

        if (webView != null) {
            if (isStripped) {
                webView.resumeTimers();
                webView.onResume();
                isStripped = false;
            }
            if (isInCallSafe) {
                webView.evaluateJavascript(
                    "window.__buffcordExitCallSafeStrip && window.__buffcordExitCallSafeStrip();",
                    null
                );
                isInCallSafe = false;
            }
            String jsPath = (targetPing != null && !targetPing.isEmpty())
                ? JSONObject.quote(targetPing)
                : "null";
            webView.evaluateJavascript(
                "window.__buffcordOnResume && window.__buffcordOnResume(" + jsPath + ");",
                null
            );
            pushStateSnapshot();
            pushLiveRamToWebView();
        }

        mainHandler.removeCallbacks(ramTicker);
        mainHandler.postDelayed(ramTicker, 1500L);
    }

    @Override
    protected void onDestroy() {
        mainHandler.removeCallbacks(ramTicker);
        PingDaemonService.stop(this);
        if (isFinishing()) {
            NativeBridge.nativeShutdown();
        }
        if (webView != null) {
            webView.destroy();
            webView = null;
        }
        super.onDestroy();
    }

    @SuppressWarnings("deprecation")
    @Override
    public void onBackPressed() {
        if (webView == null) {
            super.onBackPressed();
            return;
        }
        webView.evaluateJavascript(
            "window.__buffcordHandleBack ? window.__buffcordHandleBack() : 'unhandled'",
            value -> {
                if (value != null && value.contains("handled") && !value.contains("unhandled")) {
                    return;
                }
                if (webView != null && webView.canGoBack() && !isOnWelcome) {
                    webView.goBack();
                } else {
                    moveTaskToBack(true);
                }
            }
        );
    }

    /**
     * JavaScript -> Pure Rust IPC bridge (mirrors Windows WebView2 window.ipc.postMessage).
     */
    private final class AndroidIpcBridge {
        @JavascriptInterface
        public void postMessage(final String rawJson) {
            final String respJson = NativeBridge.nativeHandleIpc(rawJson);
            mainHandler.post(() -> applyRustAction(respJson));
        }
    }

    private void applyRustAction(String respJson) {
        if (respJson == null || respJson.isEmpty()) {
            return;
        }
        try {
            JSONObject obj = new JSONObject(respJson);
            String kind = obj.optString("kind", "noop");
            switch (kind) {
                case "push_state":
                    if (webView != null && obj.has("state")) {
                        String st = obj.getJSONObject("state").toString();
                        webView.evaluateJavascript(
                            "window.__buffcordReceiveState && window.__buffcordReceiveState(" + st + ");",
                            null
                        );
                    }
                    break;
                case "load_discord": {
                    boolean clear = obj.optBoolean("clear_session", false);
                    String tok = obj.isNull("token") ? null : obj.optString("token", null);
                    String url = obj.optString("url", DISCORD_APP_URL);
                    pendingInjectToken = tok;
                    openDiscordUrl(url, clear);
                    break;
                }
                case "load_launcher": {
                    boolean clear = obj.optBoolean("clear_session", false);
                    pendingInjectToken = null;
                    if (clear) {
                        CookieManager.getInstance().removeAllCookies(null);
                        CookieManager.getInstance().flush();
                        WebStorage.getInstance().deleteAllData();
                    }
                    showWelcomeScreen();
                    break;
                }
                case "strip_now":
                    enterGameModeStripNow();
                    moveTaskToBack(true);
                    break;
                case "test_ping": {
                    boolean playSound = obj.optBoolean("play_sound", true);
                    boolean showToast = obj.optBoolean("show_toast", true);
                    String wav = obj.optString("wav_path", NativeBridge.nativeGetPingWavPath());
                    if (playSound) {
                        NativeBridge.playWavFile(wav);
                    }
                    if (showToast) {
                        NativeBridge.postTestNotification(this);
                    }
                    break;
                }
                case "open_external": {
                    String extUrl = obj.optString("url", "");
                    if (!extUrl.isEmpty()) {
                        try {
                            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(extUrl)));
                        } catch (Throwable ignored) {}
                    }
                    break;
                }
                case "noop":
                default:
                    break;
            }
        } catch (Throwable t) {
            Log.w(TAG, "Error handling Rust IPC action", t);
        }
    }
}
