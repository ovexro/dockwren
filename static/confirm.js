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

// "More" menu on app rows: close after choosing an action or clicking elsewhere.
document.addEventListener("click", function (e) {
  var inside = e.target.closest && e.target.closest("details.more");
  document.querySelectorAll("details.more[open]").forEach(function (d) {
    if (d !== inside || (e.target.closest("button") && d.contains(e.target))) d.removeAttribute("open");
  });
});

// Do not let the 10 s list refresh close an open "More" menu.
document.addEventListener("htmx:beforeRequest", function (e) {
  var t = e.detail && e.detail.elt;
  if (t && t.id === "instances" && document.querySelector("#instances details.more[open]")) e.preventDefault();
  // Same for the container list while a graph is open (was an hx-trigger filter, which needs eval and so breaks the CSP).
  if (t && t.id === "containers" && document.querySelector("#containers details[open]")) e.preventDefault();
});

// Inline onclick/<script> are not allowed by the Content-Security-Policy, so these two small behaviours live here.
// "Close" buttons: data-clear="<id>" empties that element.
document.addEventListener("click", function (e) {
  var b = e.target.closest && e.target.closest("[data-clear]");
  var t = b && document.getElementById(b.getAttribute("data-clear"));
  if (t) t.innerHTML = "";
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
