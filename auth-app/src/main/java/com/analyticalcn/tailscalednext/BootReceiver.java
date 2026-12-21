package com.analyticalcn.tailscalednext;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.util.Log;

/** Best-effort helper revival after boot / module update; ignored if the ROM blocks auto-start. */
public class BootReceiver extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
        if (context == null || intent == null) return;
        String action = intent.getAction();
        if (!Intent.ACTION_BOOT_COMPLETED.equals(action)
                && !Intent.ACTION_MY_PACKAGE_REPLACED.equals(action)) {
            return;
        }
        try {
            Intent svc = new Intent(context, SilentAuthService.class);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(svc);
            } else {
                context.startService(svc);
            }
            Log.i(AuthWeb.TAG, "helper service requested by " + action);
        } catch (Throwable t) {
            Log.w(AuthWeb.TAG, "boot helper start failed", t);
        }
    }
}
