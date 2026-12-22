import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (p) => fs.readFileSync(path.join(ROOT, p), "utf8");

test("silent auth supports microsoft, google and github but not apple", () => {
  const auto = read("auth-app/assets/auto.js");
  const service = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/SilentAuthService.java");
  const receiver = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/AuthReceiver.java");
  const config = read("core/src/config.rs");
  const daemon = read("core/src/daemon.rs");
  assert.match(auto, /patterns\s*=\s*\{\s*microsoft:\s*\/microsoft\/i,\s*google:\s*\/google\/i,\s*github:\s*\/github\/i\s*\}/);
  assert.doesNotMatch(auto, /apple\s*:/i);
  assert.match(auto, /hasCredentialPrompt/);
  assert.match(auto, /needs-credentials/);
  assert.match(auto, /data-identifier/);
  assert.match(service, /DEFAULT_PROVIDERS = \{"microsoft", "google", "github"\}/);
  assert.match(service, /providerIndex \+ 1 < providers\.size\(\)/);
  assert.match(receiver, /getStringExtra\("providers"\)/);
  assert.match(config, /ALLOWED_PROVIDERS: \[&str; 3\] = \["microsoft", "google", "github"\]/);
  const allowedLine = config.split("\n").find((l) => l.includes("ALLOWED_PROVIDERS"));
  assert.ok(allowedLine && !allowedLine.includes("apple"));
  assert.match(daemon, /"--es", "providers"/);
});

test("visible helper copy uses generic login wording", () => {
  const activity = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/LoginActivity.java");
  const strings = read("auth-app/res/values/strings.xml");
  const index = read("web/index.html");
  assert.match(activity, /完成登录后将自动返回/);
  assert.match(activity, /登录一次，保存会话以便以后自动恢复/);
  assert.doesNotMatch(activity, /完成 Microsoft 登录/);
  assert.match(strings, /Tailscaled Next 登录助手/);
  assert.doesNotMatch(index, /完成一次 Microsoft 登录/);
});

test("android resolv.conf health warning is benign and self-healed", () => {
  const status = read("core/src/status.rs");
  const daemon = read("core/src/daemon.rs");
  assert.match(status, /fn health_is_benign/);
  assert.match(status, /resolv\.conf/);
  assert.match(status, /fetch the dns configuration/);
  assert.match(status, /effective_health/);
  assert.match(daemon, /fn heal_dns_prefs/);
  assert.match(daemon, /--accept-dns=false/);
});

test("helper is hidden by default with a temporary launcher alias and DUMP protection", () => {
  const manifest = read("auth-app/AndroidManifest.xml");
  const activity = manifest.match(/<activity\s+android:name="\.LoginActivity"[\s\S]*?<\/activity>/)?.[0] || "";
  const alias = manifest.match(/<activity-alias[\s\S]*?<\/activity-alias>/)?.[0] || "";
  assert.ok(activity.includes('android:permission="android.permission.DUMP"'));
  assert.ok(activity.includes('com.analyticalcn.tailscalednext.OPEN'));
  assert.ok(activity.includes('android:excludeFromRecents="true"'));
  assert.doesNotMatch(activity, /android\.intent\.category\.LAUNCHER/);
  assert.ok(alias.includes('android:enabled="false"'));
  assert.ok(alias.includes("android.intent.action.MAIN"));
  assert.ok(alias.includes("android.intent.category.LAUNCHER"));
  assert.match(manifest, /<service[\s\S]*?android:permission="android\.permission\.DUMP"/);
  assert.match(manifest, /<receiver[\s\S]*?android:permission="android\.permission\.DUMP"/);
  assert.match(manifest, /android\.permission\.WAKE_LOCK/);
  assert.match(manifest, /android:icon="@mipmap\/ic_launcher"/);
  assert.ok(fs.existsSync(path.join(ROOT, "auth-app/res/mipmap-anydpi-v26/ic_launcher.xml")));
  assert.ok(fs.existsSync(path.join(ROOT, "auth-app/res/drawable/ic_brand_fg.xml")));
  const login = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/LoginActivity.java");
  assert.match(login, /LaunchAlias/);
  assert.match(login, /ic_brand/);
  const service = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/SilentAuthService.java");
  assert.match(service, /PARTIAL_WAKE_LOCK/);
});

test("daemon starts hidden helper by explicit action and grants exemptions", () => {
  const daemon = read("core/src/daemon.rs");
  assert.match(daemon, /"start", "--user", "current", "-n", &comp, "-a", &action/);
  assert.match(daemon, /LaunchAlias/);
  assert.match(daemon, /START_FOREGROUND/);
  assert.match(daemon, /RUN_IN_BACKGROUND/);
  assert.match(daemon, /RUN_ANY_IN_BACKGROUND/);
  assert.match(daemon, /deviceidle/);
  assert.match(daemon, /WAKE_LOCK/);
});


test("helper auto-restarts when killed by the ROM and stuck backends are recycled", () => {
  const daemon = read("core/src/daemon.rs");
  const manifest = read("auth-app/AndroidManifest.xml");
  const receiver = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/AuthReceiver.java");
  const service = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/SilentAuthService.java");
  const boot = read("auth-app/src/main/java/com/analyticalcn/tailscalednext/BootReceiver.java");
  const auto = read("auth-app/assets/auto.js");
  assert.match(daemon, /"start-foreground-service", "--user", "0", "-n", &comp/);
  assert.match(daemon, /fn ensure_helper_service/);
  assert.match(daemon, /proactive login helper start unavailable/);
  assert.match(daemon, /fn maybe_restart_stuck_backend/);
  assert.match(daemon, /backend stuck in .* restarting tailscaled/);
  assert.match(daemon, /auto login failed cooldown elapsed; retrying/);
  assert.match(receiver, /SilentAuthService\.isRunning\(\)/);
  assert.match(receiver, /startForegroundService\(svc\)/);
  assert.match(service, /public static boolean isRunning\(\)/);
  assert.match(manifest, /android\.permission\.RECEIVE_BOOT_COMPLETED/);
  assert.match(manifest, /<receiver[\s\S]*?\.BootReceiver/);
  assert.match(boot, /ACTION_BOOT_COMPLETED/);
  assert.match(boot, /ACTION_MY_PACKAGE_REPLACED/);
  assert.match(auto, /setTimeout\(step, 250\)/);
  assert.match(auto, /setTimeout\(step, 200\)/);
});


test("managed children get a writable working directory and Tailscale log dir", () => {
  const daemon = read("core/src/daemon.rs");
  assert.match(daemon, /cmd\.current_dir\(&data\)/);
  assert.match(daemon, /cmd\.env\("TS_LOGS_DIR", &logs\)/);
  assert.match(daemon, /cmd\.env\("HOME", &data\)/);
  assert.match(daemon, /cmd\.env\("TMPDIR", &tmp\)/);
  assert.match(daemon, /std::env::set_current_dir\(&data\)/);
  assert.match(daemon, /std::env::set_var\("TS_LOGS_DIR", &logs\)/);
  assert.match(daemon, /paths::run_dir\(\)\.join\("tmp"\)/);
});


test("charging USB re-apply only runs for a saved preference", () => {
  const daemon = read("core/src/daemon.rs");
  assert.match(daemon, /charging re-apply skipped \(\{reason\}\): no saved default USB preference/);
  assert.doesNotMatch(daemon, /read_state\(\)[\s\S]{0,200}charging re-apply/);
});

test("charging re-apply restores USB debugging before applying the USB mode", () => {
  const daemon = read("core/src/daemon.rs");
  const fnBody = daemon.slice(
    daemon.indexOf("fn reapply_usb_default_on_charge"),
    daemon.indexOf("fn run_loop")
  );
  assert.match(fnBody, /adbd::usb_enabled\(\) == Some\(false\)/);
  assert.match(fnBody, /adbd::set_usb_enabled\(true\)/);
  // The switch must be restored before apply_mode so the ADB interface is
  // kept in the composition; a reversed order regresses to charging-only.
  assert.ok(
    fnBody.indexOf("set_usb_enabled(true)") < fnBody.indexOf("apply_mode(&mode)"),
    "USB debugging switch must be restored before apply_mode"
  );
});

test("USB re-apply runs on daemon start even when not charging", () => {
  const daemon = read("core/src/daemon.rs");
  const loop = daemon.slice(daemon.indexOf("fn run_loop"));
  assert.match(loop, /self\.reapply_usb_default_on_charge\("startup"\)/);
  // No longer gated behind `if charging { ... }` on the startup path.
  assert.doesNotMatch(loop, /if charging \{\s*self\.reapply_usb_default_on_charge\("startup"\)/);
});
