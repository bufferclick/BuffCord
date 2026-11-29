package dev.buffer.buffcord;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.media.AudioAttributes;
import android.media.MediaPlayer;
import android.os.Build;
import android.util.Log;

import java.io.File;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * JNI bridge between the thin Android shell and the pure-Rust BuffCord core (libbuffcord.so).
 */
public final class NativeBridge {
    private static final String TAG = "BuffCord";
    public static final String CHANNEL_PINGS = "buffcord_pings";
    public static final String CHANNEL_DAEMON = "buffcord_daemon";
    public static final String EXTRA_PING_PATH = "dev.buffer.buffcord.PING_PATH";

    private static final AtomicInteger NOTIF_SEQ = new AtomicInteger(1000);
    private static volatile Context appContext;
    private static volatile NativeBridge instance;

    static {
        System.loadLibrary("buffcord");
    }

    private NativeBridge() {}

    public static synchronized NativeBridge init(Context context) {
        appContext = context.getApplicationContext();
        ensureNotificationChannels(appContext);
        if (instance == null) {
            instance = new NativeBridge();
        }
        return instance;
    }

    public static String initRustCore(Context context) {
        NativeBridge bridge = init(context);
        File dataDir = context.getFilesDir();
        if (!dataDir.exists()) {
            //noinspection ResultOfMethodCallIgnored
            dataDir.mkdirs();
        }
        nativeInit(dataDir.getAbsolutePath(), bridge);
        return nativeGetInitialLaunchJson();
    }

    public static void ensureNotificationChannels(Context ctx) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            return;
        }
        NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null) {
            return;
        }

        if (nm.getNotificationChannel(CHANNEL_PINGS) == null) {
            NotificationChannel pings = new NotificationChannel(
                CHANNEL_PINGS,
                "BuffCord Pings",
                NotificationManager.IMPORTANCE_HIGH
            );
            pings.setDescription("Direct messages and @mentions received while stripped in Game Mode");
            // Sound is played directly via MediaPlayer using the official Discord message1 WAV.
            pings.setSound(null, null);
            pings.enableVibration(true);
            nm.createNotificationChannel(pings);
        }

        if (nm.getNotificationChannel(CHANNEL_DAEMON) == null) {
            NotificationChannel daemon = new NotificationChannel(
                CHANNEL_DAEMON,
                "BuffCord Background Service",
                NotificationManager.IMPORTANCE_MIN
            );
            daemon.setDescription("Keeps BuffCord ping daemon or active voice call alive in background");
            daemon.setSound(null, null);
            daemon.enableVibration(false);
            daemon.setShowBadge(false);
            nm.createNotificationChannel(daemon);
        }
    }

    /**
     * Called directly from Rust's Tokio Discord Gateway v10 thread when a ping arrives while stripped.
     */
    @SuppressWarnings("unused")
    public void onGatewayPing(
        String title,
        String preview,
        String pingPath,
        boolean playSound,
        boolean showToast,
        String wavPath
    ) {
        Context ctx = appContext;
        if (ctx == null) {
            return;
        }
        if (playSound && wavPath != null && !wavPath.isEmpty()) {
            playWavFile(wavPath);
        }
        if (showToast) {
            postPingNotification(ctx, title, preview, pingPath);
        }
    }

    public static void playWavFile(String wavPath) {
        if (wavPath == null || wavPath.isEmpty()) {
            return;
        }
        File f = new File(wavPath);
        if (!f.exists() || f.length() < 44) {
            return;
        }
        MediaPlayer mp = new MediaPlayer();
        try {
            mp.setAudioAttributes(
                new AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_NOTIFICATION)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                    .build()
            );
            mp.setDataSource(wavPath);
            mp.setOnCompletionListener(MediaPlayer::release);
            mp.setOnErrorListener((player, what, extra) -> {
                player.release();
                return true;
            });
            mp.prepare();
            mp.start();
        } catch (Throwable t) {
            Log.w(TAG, "Unable to play ping WAV", t);
            try {
                mp.release();
            } catch (Throwable ignored) {}
        }
    }

    private static void postPingNotification(Context ctx, String title, String preview, String pingPath) {
        NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null) {
            return;
        }
        ensureNotificationChannels(ctx);

        Intent openIntent = new Intent(ctx, MainActivity.class);
        openIntent.setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_NEW_TASK);
        if (pingPath != null && !pingPath.isEmpty()) {
            openIntent.putExtra(EXTRA_PING_PATH, pingPath);
        }

        int piFlags = PendingIntent.FLAG_UPDATE_CURRENT;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            piFlags |= PendingIntent.FLAG_IMMUTABLE;
        }
        PendingIntent pi = PendingIntent.getActivity(ctx, NOTIF_SEQ.incrementAndGet(), openIntent, piFlags);

        Notification.Builder builder;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            builder = new Notification.Builder(ctx, CHANNEL_PINGS);
        } else {
            //noinspection deprecation
            builder = new Notification.Builder(ctx);
        }

        String safeTitle = (title == null || title.isEmpty()) ? "BuffCord Ping" : title;
        String safeBody = (preview == null || preview.isEmpty()) ? "New mention or direct message" : preview;

        builder
            .setSmallIcon(R.drawable.ic_stat_buffcord)
            .setContentTitle(safeTitle)
            .setContentText(safeBody)
            .setStyle(new Notification.BigTextStyle().bigText(safeBody))
            .setAutoCancel(true)
            .setContentIntent(pi)
            .setCategory(Notification.CATEGORY_MESSAGE);

        try {
            nm.notify(NOTIF_SEQ.incrementAndGet(), builder.build());
        } catch (SecurityException se) {
            Log.w(TAG, "POST_NOTIFICATIONS permission not granted", se);
        }
    }

    public static void postTestNotification(Context ctx) {
        postPingNotification(
            ctx,
            "BuffCord Ping Test",
            "Game Mode ping alerts are armed and using the Discord ping sound.",
            ""
        );
    }

    // Native Rust JNI entrypoints implemented in src/android.rs
    public static native void nativeInit(String dataDir, Object callback);
    public static native String nativeGetWelcomeHtml();
    public static native String nativeGetInjectJs();
    public static native String nativeGetInitialLaunchJson();
    public static native String nativeGetStateJson();
    public static native String nativeGetRamJson();
    public static native String nativeGetPingWavPath();
    public static native String nativeHandleIpc(String rawJson);
    public static native String nativeEnterBackground(String currentUrl);
    public static native String nativeEnterForeground();
    public static native void nativeShutdown();
}
