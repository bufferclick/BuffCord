package dev.buffer.buffcord;

import android.Manifest;
import android.app.Notification;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.util.Log;

/**
 * Lightweight Android Foreground Service that keeps either the pure-Rust Discord Gateway
 * ping daemon (Game Mode Strip) or an active WebRTC voice/video call (Call-Safe Mode)
 * alive while the user switches to a mobile game or another app.
 */
public final class PingDaemonService extends Service {
    private static final String TAG = "BuffCordService";
    private static final int NOTIFICATION_ID = 4201;
    public static final String EXTRA_MODE = "mode";

    public static void start(Context ctx, String mode) {
        Intent intent = new Intent(ctx, PingDaemonService.class);
        intent.putExtra(EXTRA_MODE, mode);
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                ctx.startForegroundService(intent);
            } else {
                ctx.startService(intent);
            }
        } catch (Throwable t) {
            Log.w(TAG, "Unable to start foreground service (" + mode + ")", t);
        }
    }

    public static void stop(Context ctx) {
        try {
            ctx.stopService(new Intent(ctx, PingDaemonService.class));
        } catch (Throwable ignored) {}
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String mode = intent != null ? intent.getStringExtra(EXTRA_MODE) : "strip";
        if (mode == null) {
            mode = "strip";
        }
        NativeBridge.ensureNotificationChannels(this);

        Intent openIntent = new Intent(this, MainActivity.class);
        openIntent.setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        int piFlags = PendingIntent.FLAG_UPDATE_CURRENT;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            piFlags |= PendingIntent.FLAG_IMMUTABLE;
        }
        PendingIntent pi = PendingIntent.getActivity(this, 0, openIntent, piFlags);

        boolean callSafe = "call_safe".equals(mode);
        String title = callSafe ? "BuffCord Call-Safe Active" : "BuffCord Game Mode Active";
        String body = callSafe
            ? "Voice/video call kept alive in background. Tap to return instantly."
            : "Stripped to minimal RAM. Listening for pings with instant resume.";

        Notification.Builder builder;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            builder = new Notification.Builder(this, NativeBridge.CHANNEL_DAEMON);
        } else {
            //noinspection deprecation
            builder = new Notification.Builder(this);
        }

        Notification notif = builder
            .setSmallIcon(R.drawable.ic_stat_buffcord)
            .setContentTitle(title)
            .setContentText(body)
            .setOngoing(true)
            .setContentIntent(pi)
            .build();

        try {
            if (Build.VERSION.SDK_INT >= 34) {
                int fgsType = ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC;
                if (callSafe
                    && checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                        == PackageManager.PERMISSION_GRANTED) {
                    fgsType |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
                }
                startForeground(NOTIFICATION_ID, notif, fgsType);
            } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(NOTIFICATION_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
            } else {
                startForeground(NOTIFICATION_ID, notif);
            }
        } catch (Throwable t) {
            Log.w(TAG, "startForeground fallback failed", t);
            stopSelf();
        }

        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
