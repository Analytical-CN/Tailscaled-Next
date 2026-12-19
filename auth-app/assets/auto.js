(function () {
  if (window.__tsnextAutoRunning) return;
  window.__tsnextAutoRunning = true;
  var ticks = 0;
  var maxTicks = 80;

  function textOf(el) {
    return ((el.innerText || el.value || el.getAttribute('aria-label') || '') + '').replace(/\s+/g, ' ').trim().toLowerCase();
  }

  function clickEl(el) {
    if (!el) return false;
    try { el.click(); return true; } catch (e) {
      try { el.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, view: window })); return true; } catch (e2) { return false; }
    }
  }

  function pageText() {
    return document.body && document.body.innerText ? document.body.innerText : '';
  }

  function notifyDone(why) {
    try {
      if (window.TSNextBridge && window.TSNextBridge.authDone) {
        window.TSNextBridge.authDone(why || 'success');
      }
    } catch (e) {}
  }

  function isVisible(el) {
    if (!el) return false;
    if (el.disabled) return false;
    if (el.offsetParent === null) {
      var r = el.getBoundingClientRect ? el.getBoundingClientRect() : null;
      if (!r || r.width === 0 || r.height === 0) return false;
    }
    return true;
  }

  function maybeDone() {
    var href = location.href || '';
    var host = location.hostname || '';
    if (host === 'login.tailscale.com' && href.indexOf('/a/') === -1) {
      var t = (pageText() + ' ' + document.title + ' ' + href).toLowerCase();
      if (t.indexOf('success') >= 0 || t.indexOf('logged in') >= 0 || t.indexOf('tailscale is connected') >= 0 || t.indexOf('you are connected') >= 0) {
        notifyDone('success');
        return true;
      }
    }
    return false;
  }

  function step() {
    if (++ticks > maxTicks) return;
    if (maybeDone()) return;
    var host = location.hostname || '';
    var path = location.pathname || '';

    if (host === 'login.tailscale.com') {
      if (path.indexOf('/a/') === 0) {
        var form = document.getElementById('loginMicrosoft');
        if (form) { try { form.submit(); return; } catch (e) {} }
        var candidates = document.querySelectorAll('button, a');
        for (var i = 0; i < candidates.length; i++) {
          if (isVisible(candidates[i]) && textOf(candidates[i]).indexOf('microsoft') >= 0) {
            if (clickEl(candidates[i])) return;
          }
        }
      }
    } else if (host.indexOf('microsoftonline.com') >= 0 || host.indexOf('live.com') >= 0 || host.indexOf('microsoft.com') >= 0) {
      // Never attempt to fill a password. Wait if a password field is shown.
      var pw = document.querySelectorAll('input[type=password], input[name=passwd], input[name=Password]');
      for (var p = 0; p < pw.length; p++) {
        if (isVisible(pw[p])) {
          if (window.__tsnextSilentMode) notifyDone('needs-credentials');
          return;
        }
      }
      // Saved-account picker tiles (Microsoft uses a table of tiles).
      var tiles = document.querySelectorAll('#tileTable .tile, div[data-test-id="tile"], .table .table-row, .tile-container, #tileHolder .tile, [role="listitem"] a, [role="button"][data-test-id]');
      for (var t = 0; t < tiles.length; t++) {
        if (isVisible(tiles[t])) { if (clickEl(tiles[t])) return; }
      }
      var labels = ['是', 'yes', '继续', 'continue', '下一步', 'next', '登录', 'sign in', '允许', 'accept', '接受', '确定', 'ok', '是，保持登录', 'stay signed in'];
      var exclude = /取消|cancel|不是|no,|不用|use another|sign in with another|back|返回|拒绝|deny/i;
      var btns = document.querySelectorAll('button, input[type=submit], input[type=button], a[role=button]');
      for (var b = 0; b < btns.length; b++) {
        var el = btns[b];
        if (!isVisible(el)) continue;
        var label = textOf(el);
        if (!label || exclude.test(label)) continue;
        var ok = labels.indexOf(label) >= 0;
        if (!ok) {
          for (var k = 0; k < labels.length; k++) {
            if (label.indexOf(labels[k]) === 0) { ok = true; break; }
          }
        }
        if (ok && clickEl(el)) return;
      }
      var idBtn9 = document.getElementById('idSIButton9');
      if (idBtn9 && isVisible(idBtn9) && !/否|no/i.test(textOf(idBtn9))) { if (clickEl(idBtn9)) return; }
      var idBtn5 = document.getElementById('idSIButton5');
      if (idBtn5 && isVisible(idBtn5)) { if (clickEl(idBtn5)) return; }
    }
    setTimeout(step, 450);
  }

  setTimeout(step, 250);
})();
