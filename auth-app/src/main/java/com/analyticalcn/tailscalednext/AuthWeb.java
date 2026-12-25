package com.analyticalcn.tailscalednext;

import android.annotation.SuppressLint;
import android.content.Context;
import android.net.Uri;
import android.os.Build;
import android.util.Log;
import android.webkit.CookieManager;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.atomic.AtomicBoolean;

/** Shared WebView + cookie configuration and the auto-login script injection. */
final class AuthWeb {
    static final String TAG = "TSNextAuth";
    private static volatile String autoScript;

    private AuthWeb() {}

    static String autoScript(Context ctx) {
        if (autoScript == null) {
            synchronized (AuthWeb.class) {
                if (autoScript == null) {
                    try {
                        InputStream in = ctx.getAssets().open("auto.js");
                        ByteArrayOutputStream bos = new ByteArrayOutputStream();
                        byte[] buf = new byte[4096];
                        int n;
                        while ((n = in.read(buf)) > 0) bos.write(buf, 0, n);
                        in.close();
                        autoScript = new String(bos.toByteArray(), StandardCharsets.UTF_8);
                    } catch (Exception e) {
                        Log.w(TAG, "auto.js missing", e);
                        autoScript = "";
                    }
                }
            }
        }
        return autoScript;
    }

    @SuppressLint("SetJavaScriptEnabled")
    static WebView create(Context ctx) {
        WebView wv = new WebView(ctx);
        wv.setBackgroundColor(0x00000000);
        WebSettings s = wv.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setDatabaseEnabled(true);
        s.setLoadWithOverviewMode(true);
        s.setUseWideViewPort(true);
        s.setSupportMultipleWindows(false);
        s.setJavaScriptCanOpenWindowsAutomatically(true);
        s.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        CookieManager cm = CookieManager.getInstance();
        cm.setAcceptCookie(true);
        cm.setAcceptThirdPartyCookies(wv, true);
        return wv;
    }

    static void inject(WebView wv, String provider) {
        String safe = provider == null ? "" : provider.replaceAll("[^a-z]", "");
        if (!safe.isEmpty()) {
            wv.evaluateJavascript("window.__tsnextProvider='" + safe + "';", null);
        }
        String script = autoScript(wv.getContext());
        if (!script.isEmpty()) {
            wv.evaluateJavascript(script, null);
        }
    }

    static void clearView(WebView wv) {
        try {
            CookieManager.getInstance().flush();
        } catch (Throwable ignored) {
        }
    }

    static void flushCookies() {
        try {
            CookieManager.getInstance().flush();
        } catch (Throwable ignored) {
        }
    }

    static class BaseClient extends WebViewClient {
        Runnable onDone;
        Runnable onProgress;
        final AtomicBoolean done = new AtomicBoolean(false);
        volatile String lastReason = "";
        volatile String provider = "";
        /** False for invite/Accept flows where auto.js must not run. */
        volatile boolean injectScript = true;

        BaseClient(Runnable onDone, Runnable onProgress) {
            this.onDone = onDone;
            this.onProgress = onProgress;
        }

        void markDone(String reason) {
            Log.i(TAG, "page reported auth done: " + reason);
            lastReason = reason == null ? "" : reason;
            if (done.compareAndSet(false, true) && onDone != null) {
                onDone.run();
            }
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            Uri uri = request.getUrl();
            if (uri == null) return false;
            String scheme = uri.getScheme();
            if (scheme != null && (scheme.equals("http") || scheme.equals("https"))) {
                return false;
            }
            Log.i(TAG, "ignoring non-http scheme: " + scheme);
            return true;
        }

        @Override
        public void onPageFinished(WebView view, String url) {
            Log.i(TAG, "page finished: " + safeUrl(url));
            if (onProgress != null) onProgress.run();
            if (injectScript) {
                AuthWeb.inject(view, provider);
            }
        }

        @Override
        public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
            if (request != null && request.isForMainFrame()) {
                Log.w(TAG, "main frame error: " + error.getDescription());
            }
        }

        static String safeUrl(String url) {
            if (url == null) return "";
            int q = url.indexOf('?');
            int h = url.indexOf('#');
            int cut = url.length();
            if (q > 0) cut = Math.min(cut, q);
            if (h > 0) cut = Math.min(cut, h);
            return url.substring(0, cut);
        }
    }

    static class Bridge {
        private final BaseClient client;

        Bridge(BaseClient client) {
            this.client = client;
        }

        @JavascriptInterface
        public void authDone(String reason) {
            client.markDone(reason == null ? "done" : reason);
        }
    }
}
