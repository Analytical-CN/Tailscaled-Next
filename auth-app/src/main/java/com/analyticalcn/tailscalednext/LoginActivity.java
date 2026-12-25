package com.analyticalcn.tailscalednext;

import android.app.Activity;
import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.os.Bundle;
import android.text.TextUtils;
import android.util.Log;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.WebView;
import android.widget.Button;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * Visible WebView used once to bind the user's Microsoft session (persisted in
 * this app's cookie jar) and for manual repairs. Also starts the persistent
 * foreground helper service while the app is in the foreground, which lets the
 * module daemon trigger silent re-auth later without starting the app (ZUI
 * blocks auto-run starts from root but allows broadcasts to a live process).
 */
public class LoginActivity extends Activity {
    private static final String TAG = AuthWeb.TAG;
    private WebView webView;
    private TextView status;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().setStatusBarColor(Color.rgb(15, 23, 42));

        // Self-hide fallback launcher alias as soon as the window actually opens.
        try {
            getPackageManager().setComponentEnabledSetting(
                    new ComponentName(this, "com.analyticalcn.tailscalednext.LaunchAlias"),
                    PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
                    PackageManager.DONT_KILL_APP);
        } catch (Throwable ignored) {
        }
        // App is foreground here, so starting the persistent helper is allowed.
        try {
            Intent svc = new Intent(this, SilentAuthService.class);
            if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.O) {
                startForegroundService(svc);
            } else {
                startService(svc);
            }
        } catch (Throwable t) {
            Log.w(TAG, "could not start helper service", t);
        }

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.WHITE);

        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(14), dp(10), dp(8), dp(10));
        bar.setBackgroundColor(Color.rgb(15, 23, 42));
        // Same shield thumbnail as the WebUI / about card brand mark.
        ImageView mark = new ImageView(this);
        mark.setImageResource(R.drawable.ic_brand);
        int markSize = dp(26);
        LinearLayout.LayoutParams markLp = new LinearLayout.LayoutParams(markSize, markSize);
        markLp.rightMargin = dp(8);
        bar.addView(mark, markLp);
        status = new TextView(this);
        String authUrl = getIntent() != null ? getIntent().getStringExtra("auth_url") : null;
        boolean hasAuthUrl = !TextUtils.isEmpty(authUrl);
        boolean pairFlow = getIntent() != null && getIntent().getBooleanExtra("pair", false);
        status.setText(pairFlow
                ? "登录助手 · 请登录并点一次 Accept 确认，完成后关闭"
                : (hasAuthUrl
                ? "登录助手 · 完成登录后将自动返回"
                : "登录助手 · 登录一次，保存会话以便以后自动恢复"));
        status.setTextColor(Color.WHITE);
        status.setTextSize(13.5f);
        LinearLayout.LayoutParams sp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        bar.addView(status, sp);

        Button close = new Button(this);
        close.setText("关闭");
        close.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                finish();
            }
        });
        bar.addView(close, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        root.addView(bar, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        webView = AuthWeb.create(this);
        root.addView(webView, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        setContentView(root);

        String url = hasAuthUrl ? authUrl : "https://login.tailscale.com/";
        final AuthWeb.BaseClient client = new AuthWeb.BaseClient(null, null);
        client.injectScript = !pairFlow;
        client.onDone = new Runnable() {
            @Override
            public void run() {
                runOnUiThread(new Runnable() {
                    @Override
                    public void run() {
                        AuthWeb.flushCookies();
                        status.setText("登录成功，已保存会话，可以关闭返回");
                        if (webView != null) {
                            webView.postDelayed(new Runnable() {
                                @Override
                                public void run() {
                                    finish();
                                }
                            }, 900);
                        }
                    }
                });
            }
        };
        this.client = client;
        webView.addJavascriptInterface(new AuthWeb.Bridge(client), "TSNextBridge");
        webView.setWebViewClient(client);
        webView.loadUrl(url);
        Log.i(TAG, "LoginActivity opened");
    }

    private AuthWeb.BaseClient client;

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        String url = intent != null ? intent.getStringExtra("auth_url") : null;
        if (webView != null && url != null && !url.isEmpty()) {
            if (client != null) {
                client.done.set(false);
                client.lastReason = "";
                client.injectScript = !(intent != null && intent.getBooleanExtra("pair", false));
            }
            webView.loadUrl(url);
        }
    }

    private int dp(int v) {
        return (int) (v * getResources().getDisplayMetrics().density + 0.5f);
    }

    @Override
    protected void onDestroy() {
        AuthWeb.flushCookies();
        if (webView != null) {
            try {
                webView.stopLoading();
                webView.destroy();
            } catch (Throwable ignored) {
            }
            webView = null;
        }
        super.onDestroy();
    }
}
