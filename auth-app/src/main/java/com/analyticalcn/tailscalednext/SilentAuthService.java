package com.analyticalcn.tailscalednext;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.PixelFormat;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.util.Log;
import android.view.Gravity;
import android.view.WindowManager;
import android.webkit.WebView;

import java.util.ArrayList;
import java.util.List;

/**
 * Foreground service that keeps the auth helper process alive after the user
 * binds their Microsoft session once, and performs silent re-auth on demand by
 * running a 1px invisible WebView with the saved cookies + auto.js.
 */
public class SilentAuthService extends Service {
    private static final String TAG = AuthWeb.TAG;
    private static final String CHANNEL_IDLE = "tsnext_auth_idle";
    private static final String CHANNEL_RUN = "tsnext_auth_run";
    private static final int NOTIFY_ID = 4101;
    private static final long TIMEOUT_MS = 25_000;
    private static final String[] DEFAULT_PROVIDERS = {"microsoft", "google", "github"};

    private static volatile SilentAuthService instance;

    private WebView webView;
    private WindowManager windowManager;
    private WindowManager.LayoutParams params;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private AuthWeb.Bridge bridge;
    private boolean attached;
    private volatile boolean authActive;
    private final List<String> providers = new ArrayList<>();
    private int providerIndex = 0;
    private String pendingUrl = "";
    private AuthWeb.BaseClient client;
    private PowerManager.WakeLock wakeLock;

    private final Runnable timeout = new Runnable() {
        @Override
        public void run() {
            Log.w(TAG, "silent auth timed out");
            completeAuth("timeout");
        }
    };

    public static boolean isRunning() {
        return instance != null;
    }

    public static void trigger(String url, String providersCsv) {
        SilentAuthService svc = instance;
        if (svc == null) {
            Log.w(TAG, "trigger ignored: helper service not running");
            return;
        }
        svc.beginAuth(url, providersCsv);
    }

    public static void cancelAuth() {
        SilentAuthService svc = instance;
        if (svc != null) svc.completeAuth("cancelled");
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        instance = this;
        createChannels();
    }

    private void createChannels() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
            if (nm == null) return;
            NotificationChannel idle = new NotificationChannel(CHANNEL_IDLE, "自动登录助手", NotificationManager.IMPORTANCE_MIN);
            idle.setDescription("后台保持登录助手就绪，登录过期时可静默恢复");
            idle.setShowBadge(false);
            idle.enableLights(false);
            idle.enableVibration(false);
            nm.createNotificationChannel(idle);
            NotificationChannel run = new NotificationChannel(CHANNEL_RUN, "正在恢复登录", NotificationManager.IMPORTANCE_MIN);
            run.setDescription("自动恢复 Tailscale 登录时显示");
            run.setShowBadge(false);
            run.enableLights(false);
            run.enableVibration(false);
            nm.createNotificationChannel(run);
        }
    }

    private Notification buildNotification(String title, String text, String channel) {
        Notification.Builder b;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            b = new Notification.Builder(this, channel);
        } else {
            b = new Notification.Builder(this);
        }
        return b.setSmallIcon(R.drawable.ic_stat_auth)
                .setContentTitle(title)
                .setContentText(text)
                .setOngoing(true)
                .build();
    }

    private void updateNotification(String title, String text, String channel) {
        NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        if (nm != null) nm.notify(NOTIFY_ID, buildNotification(title, text, channel));
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                startForeground(NOTIFY_ID, buildNotification("Tailscaled Next 登录助手", "自动恢复已就绪", CHANNEL_IDLE), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
            } else {
                startForeground(NOTIFY_ID, buildNotification("Tailscaled Next 登录助手", "自动恢复已就绪", CHANNEL_IDLE));
            }
        } catch (Throwable t) {
            Log.e(TAG, "startForeground failed", t);
            stopSelf();
            return START_NOT_STICKY;
        }
        String url = intent != null ? intent.getStringExtra("auth_url") : null;
        if (url != null && !url.isEmpty()) {
            beginAuth(url, intent.getStringExtra("providers"));
        } else {
            Log.i(TAG, "helper service persistent and idle");
        }
        return START_STICKY;
    }

    private void beginAuth(final String url, String providersCsv) {
        providers.clear();
        if (providersCsv != null && !providersCsv.isEmpty()) {
            for (String raw : providersCsv.split(",")) {
                String p = raw.trim().toLowerCase();
                if (("microsoft".equals(p) || "google".equals(p) || "github".equals(p)) && !providers.contains(p)) {
                    providers.add(p);
                }
            }
        }
        if (providers.isEmpty()) {
            for (String p : DEFAULT_PROVIDERS) providers.add(p);
        }
        pendingUrl = url;
        providerIndex = 0;
        try {
            PowerManager pm = (PowerManager) getSystemService(POWER_SERVICE);
            if (pm != null) {
                if (wakeLock == null) {
                    wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "TSNext:silentAuth");
                    wakeLock.setReferenceCounted(false);
                }
                if (!wakeLock.isHeld()) wakeLock.acquire(120_000L);
            }
        } catch (Throwable t) {
            Log.w(TAG, "wakelock acquire failed", t);
        }
        updateNotification("Tailscaled Next", "正在使用已保存的账户自动恢复登录…", CHANNEL_RUN);
        Log.i(TAG, "silent auth requested; providers=" + providers);
        startAttempt();
    }

    private void startAttempt() {
        if (providerIndex >= providers.size()) {
            completeAuth("needs-credentials");
            return;
        }
        handler.removeCallbacks(timeout);
        authActive = true;
        handler.postDelayed(timeout, TIMEOUT_MS);
        Log.i(TAG, "trying provider: " + providers.get(providerIndex));
        openHidden(pendingUrl);
    }

    private void openHidden(final String url) {
        handler.post(new Runnable() {
            @Override
            public void run() {
                try {
                    if (webView == null) {
                        webView = AuthWeb.create(SilentAuthService.this);
                        windowManager = (WindowManager) getSystemService(WINDOW_SERVICE);
                        client = new AuthWeb.BaseClient(null, null);
                        client.onDone = new Runnable() {
                            @Override
                            public void run() {
                                final String reason = client.lastReason;
                                AuthWeb.flushCookies();
                                Log.i(TAG, "silent auth page finished: " + reason);
                                handler.post(new Runnable() {
                                    @Override
                                    public void run() {
                                        handlePageDone(reason);
                                    }
                                });
                            }
                        };
                        bridge = new AuthWeb.Bridge(client);
                        webView.addJavascriptInterface(bridge, "TSNextBridge");
                        webView.setWebViewClient(client);
                        params = new WindowManager.LayoutParams(
                                1, 1,
                                Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                                        ? WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
                                        : WindowManager.LayoutParams.TYPE_PHONE,
                                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                                        | WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                                        | WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
                                        | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                                PixelFormat.TRANSLUCENT);
                        params.gravity = Gravity.TOP | Gravity.START;
                        params.x = 0;
                        params.y = 0;
                        params.alpha = 0.01f;
                        if (windowManager != null) {
                            windowManager.addView(webView, params);
                            attached = true;
                        } else {
                            Log.w(TAG, "no window manager; loading unattached WebView");
                        }
                    }
                    if (client != null) {
                        client.provider = providers.get(Math.min(providerIndex, providers.size() - 1));
                        client.done.set(false);
                        client.lastReason = "";
                    }
                    webView.evaluateJavascript("window.__tsnextSilentMode = true;", null);
                    webView.loadUrl(url);
                } catch (Throwable t) {
                    Log.e(TAG, "openHidden failed", t);
                    completeAuth("load-error");
                }
            }
        });
    }

    private void handlePageDone(final String reason) {
        if ("needs-credentials".equals(reason) && providerIndex + 1 < providers.size()) {
            providerIndex++;
            Log.i(TAG, "no saved session for provider; trying next: " + providers.get(providerIndex));
            startAttempt();
            return;
        }
        completeAuth(reason);
    }

    private void completeAuth(final String reason) {
        handler.removeCallbacks(timeout);
        authActive = false;
        try {
            if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
        } catch (Throwable ignored) {
        }
        handler.post(new Runnable() {
            @Override
            public void run() {
                closeWebView();
            }
        });
        if ("timeout".equals(reason)) {
            updateNotification("Tailscaled Next 登录助手", "自动恢复超时，等待下次重试", CHANNEL_IDLE);
        } else if ("needs-credentials".equals(reason)) {
            updateNotification("Tailscaled Next 登录助手", "需要手动登录：请打开登录助手完成一次登录", CHANNEL_IDLE);
        } else if ("cancelled".equals(reason)) {
            updateNotification("Tailscaled Next 登录助手", "自动恢复已取消", CHANNEL_IDLE);
        } else if ("success".equals(reason)) {
            updateNotification("Tailscaled Next 登录助手", "登录已恢复 · 自动恢复已就绪", CHANNEL_IDLE);
        } else {
            updateNotification("Tailscaled Next 登录助手", "自动恢复未完成 · 自动恢复已就绪", CHANNEL_IDLE);
        }
    }

    private void closeWebView() {
        if (webView == null) return;
        try {
            webView.stopLoading();
            webView.evaluateJavascript("window.__tsnextAutoRunning = false;", null);
        } catch (Throwable ignored) {
        }
        AuthWeb.flushCookies();
    }

    @Override
    public void onDestroy() {
        instance = null;
        try {
            if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
        } catch (Throwable ignored) {
        }
        handler.removeCallbacksAndMessages(null);
        if (webView != null) {
            if (attached && windowManager != null) {
                try {
                    windowManager.removeView(webView);
                } catch (Throwable ignored) {
                }
            }
            try {
                webView.destroy();
            } catch (Throwable ignored) {
            }
            webView = null;
        }
        AuthWeb.flushCookies();
        try {
            stopForeground(STOP_FOREGROUND_REMOVE);
        } catch (Throwable ignored) {
        }
        super.onDestroy();
    }
}
