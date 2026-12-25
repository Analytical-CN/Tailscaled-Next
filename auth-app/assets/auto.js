(function () {
  if (window.__tsnextAutoRunning) return;
  window.__tsnextAutoRunning = true;
  var ticks = 0;
  var maxTicks = 80;
  var silent = !!window.__tsnextSilentMode;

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
    // Device-share invite / Accept pages live under /admin/invite; the user
    // must confirm manually, so never auto-complete or close them here.
    if (host === 'login.tailscale.com' && (location.pathname || '').indexOf('/admin/invite') === 0) {
      return false;
    }
    if (host === 'login.tailscale.com' && href.indexOf('/a/') === -1) {
      var t = (pageText() + ' ' + document.title + ' ' + href).toLowerCase();
      if (t.indexOf('success') >= 0 || t.indexOf('logged in') >= 0 || t.indexOf('tailscale is connected') >= 0 || t.indexOf('you are connected') >= 0) {
        notifyDone('success');
        return true;
      }
    }
    return false;
  }

  // A visible login/email/password field means the saved session for this
  // provider is missing or expired. Never type credentials; let the helper
  // fall back to the next provider (silent) or wait for the user (visible).
  function hasCredentialPrompt() {
    var sel = 'input[type=password], input[name=passwd], input[name=Password], input[type=email], ' +
      'input[name=loginfmt], input[name=identifier], input[name=login], input[name=username], ' +
      'input[id=login_field], input[autocomplete=username]';
    var list = document.querySelectorAll(sel);
    for (var i = 0; i < list.length; i++) {
      if (isVisible(list[i])) return true;
    }
    return false;
  }

  function clickProvider(want) {
    var forms = document.querySelectorAll('form');
    for (var i = 0; i < forms.length; i++) {
      var inp = forms[i].querySelector('input[name="provider"]');
      if (!inp) continue;
      var pv = (inp.value || '').toLowerCase();
      if (pv === want) {
        try { forms[i].submit(); return true; } catch (e) {
          var submit = forms[i].querySelector('button[type=submit], button, input[type=submit]');
          if (submit && clickEl(submit)) return true;
        }
      }
    }
    var patterns = { microsoft: /microsoft/i, google: /google/i, github: /github/i };
    var re = patterns[want];
    if (re) {
      var els = document.querySelectorAll('button, a');
      for (var j = 0; j < els.length; j++) {
        if (isVisible(els[j]) && re.test(textOf(els[j]))) {
          if (clickEl(els[j])) return true;
        }
      }
    }
    return false;
  }

  function clickAccountOrConsent() {
    // Saved-account tiles: Microsoft account picker, Google account chooser,
    // and generic list-style pickers.
    var tiles = document.querySelectorAll(
      '#tileTable .tile, div[data-test-id="tile"], .table .table-row, .tile-container, ' +
      '[data-identifier], [data-email], #account-list li, div[role="listitem"], .account-list-item, .accountTile'
    );
    for (var t = 0; t < tiles.length; t++) {
      if (isVisible(tiles[t])) {
        if (clickEl(tiles[t])) return true;
        var link = tiles[t].querySelector('a, button');
        if (link && clickEl(link)) return true;
      }
    }
    var labels = ['是', 'yes', '继续', 'continue', '下一步', 'next', '登录', 'sign in', '允许', 'accept', '接受', '确定', 'ok',
      '是，保持登录', 'stay signed in', '授权', 'authorize', 'approve', '同意', '我了解', 'i understand'];
    var exclude = /取消|cancel|不是|no,|不用|use another|sign in with another|back|返回|拒绝|deny|switch account|使用其他账户/i;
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
      if (ok && clickEl(el)) return true;
    }
    var idBtn9 = document.getElementById('idSIButton9');
    if (idBtn9 && isVisible(idBtn9) && !/否|no/i.test(textOf(idBtn9))) { if (clickEl(idBtn9)) return true; }
    var idBtn5 = document.getElementById('idSIButton5');
    if (idBtn5 && isVisible(idBtn5)) { if (clickEl(idBtn5)) return true; }
    return false;
  }

  function step() {
    if (++ticks > maxTicks) return;
    if (maybeDone()) return;
    // Visible binding mode: user picks any provider manually; only detect success.
    if (!silent) {
      setTimeout(step, 250);
      return;
    }
    var host = location.hostname || '';
    var path = location.pathname || '';
    if (host === 'login.tailscale.com' && path.indexOf('/a/') === 0) {
      var want = (window.__tsnextProvider || 'microsoft').toLowerCase();
      if (clickProvider(want)) return;
    } else if (hasCredentialPrompt()) {
      notifyDone('needs-credentials');
      return;
    } else {
      if (clickAccountOrConsent()) return;
    }
    setTimeout(step, 200);
  }

  setTimeout(step, 150);
})();
