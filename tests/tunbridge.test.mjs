import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (p) => fs.readFileSync(path.join(ROOT, p), "utf8");

test("bridge main loop wakes for every socket progress state", () => {
  const mod = read("core/src/tunbridge/mod.rs");
  assert.match(mod, /let can_drain = sock\.can_recv\(\)/);
  assert.match(mod, /let can_push = !f\.in_pending\.is_empty\(\) && sock\.can_send\(\)/);
  assert.match(mod, /let need_close = !f\.app_eof && st == TcpState::CloseWait && !sock\.can_recv\(\)/);
  assert.match(mod, /let need_cleanup = st == TcpState::Closed \|\| st == TcpState::TimeWait/);
  assert.match(mod, /if can_drain \|\| can_push \|\| need_close \|\| need_cleanup \{\s*consider\(now_ms\);/);
});

test("app half-close propagates FIN to the SOCKS pump", () => {
  const mod = read("core/src/tunbridge/mod.rs");
  assert.match(mod, /app_eof: bool/);
  assert.match(mod, /sock\.state\(\) == TcpState::CloseWait/);
  assert.match(mod, /flows\[i\]\.app_eof = true;\s*flows\[i\]\.out_tx = None;/);
});

test("TUN writes retry on EAGAIN instead of silently dropping packets", () => {
  const tun = read("core/src/tunbridge/tun.rs");
  assert.match(tun, /io::ErrorKind::WouldBlock =>/);
  assert.match(tun, /libc::POLLOUT/);
  assert.match(tun, /tun write queue full/);
  assert.doesNotMatch(tun, /WouldBlock \|\| err\.kind\(\) == io::ErrorKind::Interrupted\) \{\s*return Ok\(\(\)\)/);
});

test("SOCKS writer thread wakes the main loop when out_rx space frees", () => {
  const mod = read("core/src/tunbridge/mod.rs");
  const start = mod.indexOf("let stop_w = stop;");
  assert.ok(start >= 0, "writer thread block missing");
  const end = mod.indexOf("let _ = writer.shutdown", start);
  assert.ok(end > start, "writer shutdown marker missing");
  const writer = mod.slice(start, end);
  assert.match(writer, /writer\.write_all\(&chunk\)/);
  // Without this wake a full bounded channel leaves out_retry pending and
  // the main loop asleep until the peer's persist probe (~200 ms stall).
  assert.match(writer, /waker\.wake\(\);/);
});
