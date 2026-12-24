// Styled confirmation dialog for every hx-confirm, instead of the browser's confirm() pop-up.
(() => {
  let dlg;
  const build = () => {
    dlg = document.createElement('dialog');
    dlg.className = 'confirm';
    dlg.setAttribute('aria-labelledby', 'confirm-msg');
    dlg.innerHTML = '<form method="dialog"><p id="confirm-msg"></p><div class="confirm-actions">' +
      '<button type="submit" value="cancel" class="confirm-cancel">Cancel</button>' +
      '<button type="submit" value="ok" class="confirm-ok primary"></button></div></form>';
    document.body.appendChild(dlg);
    return dlg;
  };
  document.addEventListener('htmx:confirm', (e) => {
    if (!e.detail.question) return;
    e.preventDefault();
    const d = dlg || build();
    const el = e.detail.elt;
    const danger = !!el && (el.matches('.danger') || !!el.querySelector('button.danger'));
    const label = (el && (el.matches('button') ? el : el.querySelector('button[type=submit], button:not([type])')))?.textContent.trim();
    d.querySelector('#confirm-msg').textContent = e.detail.question;
    const ok = d.querySelector('.confirm-ok');
    ok.textContent = label && label.length <= 28 ? label : 'Confirm';
    ok.classList.toggle('danger', danger);
    ok.classList.toggle('primary', !danger);
    d.returnValue = 'cancel';
    d.onclose = () => { if (d.returnValue === 'ok') e.detail.issueRequest(true); };
    d.showModal();
    d.querySelector('.confirm-cancel').focus();
  });
})();

// Do not let the 10 s list refresh close an opened app row.
document.addEventListener("htmx:beforeRequest", function (e) {
  var t = e.detail && e.detail.elt;
  if (t && t.id === "instances" && document.querySelector("#instances details[open]")) e.preventDefault();
  // Same for the container list while a graph is open (was an hx-trigger filter, which needs eval and so breaks the CSP).
  if (t && t.id === "containers" && document.querySelector("#containers details[open]")) e.preventDefault();
});

// A refresh that was already on its way when a row was opened would still swap and close it: drop that late answer too.
// Only the list's own poll (the element that sent the request IS the list), never a button's action that targets the list.
document.addEventListener("htmx:beforeSwap", function (e) {
  var d = e.detail || {};
  var id = d.requestConfig && d.requestConfig.elt && d.requestConfig.elt.id;  // the element that SENT the request (detail.elt is the swap target)
  if ((id === "instances" || id === "containers") && d.target && d.target.id === id && document.querySelector("#" + id + " details[open]")) d.shouldSwap = false;
});

// Inline onclick/<script> are not allowed by the Content-Security-Policy, so these two small behaviours live here.
// An app's dialog takes the place of the list or catalog (CSS, pages.css): remember where the page was
// when it opened and go back there when it closes.
var listScroll = 0;
document.addEventListener("htmx:beforeSwap", function (e) {
  var t = e.detail && e.detail.target;
  if (t && t.id === "install" && !t.firstChild) listScroll = window.scrollY;
});
// It also gets its own history entry, so the browser's (or the phone's) Back button closes it instead of
// leaving the page. Watching the element covers every way it fills or empties.
(() => {
  const box = document.getElementById("install");
  if (!box) return;
  const onEntry = () => !!(history.state && history.state.dialog);
  new MutationObserver(() => {
    if (box.firstChild && !onEntry()) {
      history.scrollRestoration = "manual";  // the list is still hidden when the browser would scroll
      history.pushState({ dialog: true }, "");
    } else if (!box.firstChild && onEntry()) {
      history.back();  // closed on the page: drop its entry
    }
  }).observe(box, { childList: true });
  window.addEventListener("popstate", () => {
    if (onEntry()) return;
    if (box.firstChild) {
      const ask = document.querySelector("dialog.confirm[open]");
      if (ask) ask.close();
      box.innerHTML = "";
      window.scrollTo(0, listScroll);
    }
    history.scrollRestoration = "auto";
  });
  if (onEntry()) history.back();  // reloaded with a dialog open: it is gone, so is its entry
})();
// "Close" buttons and "Back to" links: data-clear="<id>" empties that element.
document.addEventListener("click", function (e) {
  var b = e.target.closest && e.target.closest("[data-clear]");
  var t = b && document.getElementById(b.getAttribute("data-clear"));
  if (!t) return;
  e.preventDefault();  // a "Back to" link keeps its href for a page without this script
  t.innerHTML = "";
  if (t.id === "install") window.scrollTo(0, listScroll);
});
// The self-update "restarting" note reloads the page after data-reload-after milliseconds.
document.addEventListener("htmx:load", function (e) {
  var t = e.target;
  var m = t && (t.matches && t.matches("[data-reload-after]") ? t : t.querySelector && t.querySelector("[data-reload-after]"));
  if (m) setTimeout(function () { location.reload(); }, parseInt(m.getAttribute("data-reload-after"), 10) || 30000);
});

// An action the server refuses (409 busy, 403, 404, 5xx) comes back with no page to swap in, so htmx shows nothing
// and the button looks dead. Say what happened in a toast instead; it goes away by itself.
document.addEventListener("htmx:responseError", function (e) {
  var s = e.detail && e.detail.xhr ? e.detail.xhr.status : 0;
  var msg = s === 409 ? "That app is busy: another operation is running on it. Wait for it to finish, then try again."
    : s === 403 ? "Not allowed. Reload the page and try again."
    : s === 404 ? "Not found. It may have been removed; reload the page."
    : "The request failed (HTTP " + s + "). Try again, and check the logs if it keeps happening.";
  var t = document.getElementById("toast");
  if (!t) {
    t = document.createElement("p");
    t.id = "toast";
    t.setAttribute("role", "alert");
    document.body.appendChild(t);
  }
  t.textContent = msg;
  clearTimeout(t._timer);
  t._timer = setTimeout(function () { t.remove(); }, 9000);
});

// On a narrow screen the tab bar scrolls sideways: bring the open tab into view (scripts are deferred, so the bar is there).
(() => {
  const cur = document.querySelector('.tabs a[aria-current="page"]');
  if (!cur) return;
  const over = cur.getBoundingClientRect().right - cur.parentElement.getBoundingClientRect().right;
  if (over > 0) cur.parentElement.scrollLeft += over;
})();
