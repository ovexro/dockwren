// Passkey (WebAuthn) client: registration in Settings, sign-in on the login page, and a passkey in
// place of the typed code where an action asks to be confirmed. Also the code fields' keyboard.
(() => {
  const enc = (buf) =>
    btoa(String.fromCharCode(...new Uint8Array(buf))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const dec = (s) => {
    s = s.replace(/-/g, '+').replace(/_/g, '/');
    s += '='.repeat((4 - (s.length % 4)) % 4);
    return Uint8Array.from(atob(s), (c) => c.charCodeAt(0)).buffer;
  };
  const post = async (url, body) => {
    const r = await fetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    return r.json().catch(() => ({ ok: false, error: 'Unexpected answer from the panel.' }));
  };
  const say = (el, text) => {
    if (el) el.textContent = text;
  };
  const fail = (e) => (e && e.name === 'NotAllowedError' ? 'Cancelled or timed out.' : (e && e.message) || 'Failed.');

  async function add(btn) {
    const msg = document.querySelector('[data-pk-msg]');
    if (!window.PublicKeyCredential) return say(msg, 'This browser has no passkey support.');
    const field = (name) => (document.querySelector(name) || {}).value || '';
    btn.disabled = true;
    try {
      const o = await post('/settings/passkeys/options', {
        password: field('[data-pk-password]'),
        code: field('[data-pk-code]'),
      });
      if (o.ok === false) return say(msg, o.error);
      const pk = o.publicKey;
      pk.challenge = dec(pk.challenge);
      pk.user.id = dec(pk.user.id);
      pk.excludeCredentials = pk.excludeCredentials.map((c) => ({ ...c, id: dec(c.id) }));
      const cred = await navigator.credentials.create({ publicKey: pk });
      const name = (document.querySelector('[data-pk-name]') || {}).value || '';
      const res = await post('/settings/passkeys/register', {
        pending: o.pending,
        id: enc(cred.rawId),
        clientDataJSON: enc(cred.response.clientDataJSON),
        attestationObject: enc(cred.response.attestationObject),
        name,
      });
      if (!res.ok) return say(msg, res.error);
      const box = document.getElementById('passkeys');
      box.outerHTML = res.html;
      // Not an htmx swap: wire up the new block and refresh what depends on it.
      htmx.process(document.getElementById('passkeys'));
      asked = null;
      decorate(document.getElementById('passkeys'));
      htmx.trigger(document.body, 'recovery-changed');
    } catch (e) {
      say(msg, fail(e));
    } finally {
      btn.disabled = false;
    }
  }

  async function login(root) {
    const msg = root.querySelector('[data-pk-msg]');
    const o = JSON.parse(root.dataset.options);
    if (!window.PublicKeyCredential) return say(msg, 'This browser has no passkey support. Use a code below.');
    const pk = o.publicKey;
    pk.challenge = dec(pk.challenge);
    pk.allowCredentials = pk.allowCredentials.map((c) => ({ ...c, id: dec(c.id) }));
    try {
      const cred = await navigator.credentials.get({ publicKey: pk });
      const res = await post('/login/passkey', {
        pending: o.pending,
        id: enc(cred.rawId),
        clientDataJSON: enc(cred.response.clientDataJSON),
        authenticatorData: enc(cred.response.authenticatorData),
        signature: enc(cred.response.signature),
      });
      if (res.ok) location.href = '/';
      else say(msg, (res.error || 'Failed.') + ' Start again from the password step.');
    } catch (e) {
      say(msg, fail(e) + ' Use the button to try again, or a code below.');
    }
  }

  // ---------- code fields on a phone ----------

  const relabel = (field) => {
    const text = field.parentElement.firstChild;
    if (!text || text.nodeType !== 3) return;
    if (text.textContent.trim() === 'Code') text.textContent = 'Recovery code ';
    else text.textContent = text.textContent.replace('Current code', 'Recovery code');
  };
  const fullKeyboard = (field) => {
    field.removeAttribute('inputmode');
    field.setAttribute('autocapitalize', 'off');
    field.setAttribute('spellcheck', 'false');
    relabel(field);
  };
  // A numeric keypad suits the app's code, but a recovery code has letters: offer the switch where the keypad shows.
  function keypad(field) {
    if (field.getAttribute('inputmode') !== 'numeric' || !window.matchMedia('(pointer: coarse)').matches) return;
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.textContent = 'Use a recovery code';
    btn.setAttribute('data-full-keyboard', '');
    field.parentElement.after(btn);
    btn.addEventListener('click', () => {
      fullKeyboard(field);
      btn.remove();
      // A phone keeps the old keyboard while the field stays focused.
      field.blur();
      field.focus();
    });
  }

  // ---------- confirmation prompts: input[data-reauth-code] ----------

  let asked = null;
  const factors = () =>
    asked || (asked = fetch('/reauth/passkey').then((r) => r.json()).catch(() => ((asked = null), {})));

  async function decorate(root) {
    if (!root || !root.querySelectorAll) return;
    const fields = [...root.querySelectorAll('input[data-reauth-code]:not([data-reauth-ready])')];
    if (!fields.length) return;
    fields.forEach((f) => f.setAttribute('data-reauth-ready', ''));
    const can = await factors();
    for (const field of fields) {
      const label = field.parentElement;
      // Without an authenticator app only a recovery code can be typed.
      if (can.totp === false) fullKeyboard(field);
      else keypad(field);
      if (!can.passkey || !window.PublicKeyCredential) continue;
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.textContent = 'Confirm with passkey';
      btn.setAttribute('data-pk-confirm', '');
      const msg = document.createElement('small');
      msg.setAttribute('role', 'status');
      label.after(btn, msg);
      btn.addEventListener('click', () => confirmWith(btn, field, msg));
    }
  }

  async function confirmWith(btn, field, msg) {
    const form = field.closest('form');
    const password = form
      ? form.elements[field.name === 'panel_code' ? 'panel_password' : 'password']
      : document.querySelector('[data-pk-password]');
    say(msg, '');
    if (password && !password.value) {
      password.focus();
      return say(msg, 'Type your password first.');
    }
    if (form) {
      // Everything else in the form must be filled; this field is what the passkey fills.
      const required = field.required;
      field.required = false;
      const ok = form.reportValidity();
      field.required = required;
      if (!ok) return;
    }
    btn.disabled = true;
    try {
      const o = await post('/reauth/passkey', {});
      if (o.ok === false) return say(msg, o.error);
      const pk = o.publicKey;
      pk.challenge = dec(pk.challenge);
      pk.allowCredentials = pk.allowCredentials.map((c) => ({ ...c, id: dec(c.id) }));
      const cred = await navigator.credentials.get({ publicKey: pk });
      field.value = 'pk:' + JSON.stringify({
        pending: o.pending,
        id: enc(cred.rawId),
        clientDataJSON: enc(cred.response.clientDataJSON),
        authenticatorData: enc(cred.response.authenticatorData),
        signature: enc(cred.response.signature),
      });
      if (!form) return say(msg, 'Passkey confirmed. Now add the new one.');
      form.requestSubmit();
      // A plain form has read its fields by now; an htmx one may still be asking "are you sure?".
      if (!form.hasAttribute('hx-post')) field.value = '';
    } catch (e) {
      say(msg, fail(e));
    } finally {
      btn.disabled = false;
    }
  }

  // A used or abandoned answer must not stay in the box.
  const forget = () => {
    document.querySelectorAll('input[data-reauth-code]').forEach((f) => {
      if (f.value.startsWith('pk:')) f.value = '';
    });
  };
  document.addEventListener('htmx:afterRequest', (ev) => {
    forget();
    const cfg = ev.detail.requestConfig;
    if (cfg && cfg.verb === 'post' && /^\/settings\/(2fa|passkeys)\//.test(cfg.path)) {
      asked = null;
      htmx.trigger(document.body, 'recovery-changed');
    }
  });
  document.addEventListener('close', (ev) => {
    if (ev.target.matches && ev.target.matches('dialog.confirm') && ev.target.returnValue !== 'ok') forget();
  }, true);
  document.addEventListener('focusin', (ev) => {
    if (ev.target.value && String(ev.target.value).startsWith('pk:')) ev.target.value = '';
  });
  document.addEventListener('htmx:load', (ev) => decorate(ev.target));

  document.addEventListener('click', (ev) => {
    const a = ev.target.closest('[data-pk-add]');
    if (a) add(a);
    const l = ev.target.closest('[data-pk-login]');
    if (l) login(document.getElementById('pk-login'));
  });
  window.addEventListener('DOMContentLoaded', () => {
    const root = document.getElementById('pk-login');
    if (root) login(root);
    decorate(document);
    document.querySelectorAll('input[data-recovery-code]').forEach(keypad);
  });
})();
