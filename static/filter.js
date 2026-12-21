// Filter box above the Containers and Installed-apps lists. The lists are swapped by htmx every few seconds, so the box lives outside
// them and the filter is applied again after each swap. A row stays when the box text is in its summary line (name, image, status);
// on Containers a group stays whole when its title matches. Rows that are filtered out are un-ticked, so a bulk action never reaches an app you cannot see.
(() => {
  const norm = (s) => s.toLowerCase().replace(/\s+/g, ' ');
  function apply(box) {
    const list = document.querySelector(box.dataset.list);
    if (!list) return;
    const q = norm(box.value.trim());
    const rows = list.querySelectorAll('.crow');
    box.hidden = rows.length === 0;
    let shown = 0;
    list.querySelectorAll('.cgroup').forEach((g) => {
      const whole = q !== '' && norm(g.getAttribute('aria-label') || '').includes(q);
      let any = false;
      g.querySelectorAll('.crow').forEach((r) => {
        const hide = q !== '' && !whole && !norm(r.querySelector('summary').textContent).includes(q);
        r.hidden = hide;
        if (hide) r.querySelectorAll('.bulk-pick').forEach((c) => { c.checked = false; });
        else any = true;
      });
      g.hidden = !any;
      if (any) shown += g.querySelectorAll('.crow:not([hidden])').length;
    });
    const none = document.getElementById('list-filter-none');
    if (none) none.hidden = !(q !== '' && rows.length > 0 && shown === 0);
  }
  const box = () => document.getElementById('list-filter');
  document.addEventListener('input', (e) => { if (e.target === box()) apply(e.target); });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && e.target === box() && box().value !== '') { box().value = ''; apply(box()); }
  });
  document.addEventListener('htmx:afterSwap', () => { if (box()) apply(box()); });
})();
