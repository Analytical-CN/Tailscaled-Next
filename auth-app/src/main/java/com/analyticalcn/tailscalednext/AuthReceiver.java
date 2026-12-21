package com.analyticalcn.tailscalednext;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.util.Log;

/** Receives triggers from the module daemon while the persistent helper service is alive. */
public class AuthReceiver extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
        if (intent == null) return;
        String action = intent.getAction();
        if ("com.analyticalcn.tailscalednext.STOP".equals(action)) {
            Log.i(AuthWeb.TAG, "stop broadcast received");
            SilentAuthService.cancelAuth();
            return;
        }
        String url = intent.getStringExtra("auth_url");
        if (url == null || url.isEmpty()) {
            Log.w(AuthWeb.TAG, "trigger without auth_url");
            return;
        }
        String providers = intent.getStringExtra("providers");
        Log.i(AuthWeb.TAG, "trigger broadcast received");
        if (SilentAuthService.isRunning()) {
            SilentAuthService.trigger(url, providers);
            return;
        }
        try {
            Intent svc = new Intent(context, SilentAuthService.class);
            svc.putExtra("auth_url", url);
            if (providers != null) svc.putExtra("providers", providers);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(svc);
            } else {
                context.startService(svc);
            }
            Log.i(AuthWeb.TAG, "receiver started helper service");
        } catch (Throwable t) {
            Log.w(AuthWeb.TAG, "receiver service start failed", t);
        }
    }
}
