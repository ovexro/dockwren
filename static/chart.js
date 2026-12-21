/* Resources and container graphs: point at a chart to read exact values.
   The charts are plain SVG drawn by the server (viewBox 240 x 60); every <svg data-t0 data-t1 data-max data-unit>
   carries what is needed to turn a pointer position back into a time and a value. One delegated listener, so the
   10-second refresh (which replaces the markup) needs no re-binding. */
(() => {
  const W = 240, H = 60;
  const bytes = v => {
    const u = ['B', 'KB', 'MB', 'GB', 'TB'];
    let i = 0;
    while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
    return i === 0 ? Math.round(v) + ' B' : v.toFixed(1) + ' ' + u[i];
  };
  const fmt = {
    pct: v => (v < 10 ? v.toFixed(1) : Math.round(v)) + '%',
    bytes,
    bps: v => bytes(v) + '/s',
    num: v => v.toFixed(2),
    deg: v => Math.round(v) + ' \u00b0C',
  };
  const points = poly => {
    if (!poly._pts) {
      poly._pts = poly.getAttribute('points').trim().split(/\s+/).filter(Boolean)
        .map(p => p.split(',').map(Number));
    }
    return poly._pts;
  };
  const nearest = (pts, x) => pts.reduce((a, b) => (Math.abs(b[0] - x) < Math.abs(a[0] - x) ? b : a));
  const when = (t, span) => {
    const d = new Date(t * 1000);
    if (span > 36 * 3600) return d.toLocaleString([], { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
    if (span > 3 * 3600) return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
  };
  let open = null, timer = 0;
  const hide = () => {
    if (!open) return;
    open.classList.remove('hover');
    open = null;
  };
  /* The page refreshes itself every 10 s; while someone is reading a value, keep the chart still. */
  document.addEventListener('htmx:beforeRequest', e => {
    const el = e.detail && e.detail.elt;
    if (open && el && (el.id === 'metrics' || (el.classList && el.classList.contains('graphs'))) && el.contains(open)) {
      e.preventDefault();
    }
  });
  document.addEventListener('pointermove', e => {
    const svg = e.target.closest && e.target.closest('.chart svg[data-t0]');
    const fig = svg && svg.closest('.chart');
    if (!fig) { hide(); return; }
    if (open && open !== fig) hide();
    open = fig;
    clearTimeout(timer);
    if (e.pointerType === 'touch') timer = setTimeout(hide, 6000);
    const box = svg.getBoundingClientRect();
    const x = Math.min(W, Math.max(0, (e.clientX - box.left) / box.width * W));
    const t0 = +svg.dataset.t0, t1 = +svg.dataset.t1, max = +svg.dataset.max;
    const f = fmt[svg.dataset.unit] || fmt.num;
    const rows = [];
    let at = x;
    svg.querySelectorAll('polyline').forEach(poly => {
      const pts = points(poly);
      if (!pts.length) return;
      const p = nearest(pts, x);
      at = p[0];
      rows.push((poly.dataset.name ? poly.dataset.name + ' ' : '') + f((H - p[1]) / H * max));
    });
    if (!rows.length) { hide(); return; }
    const cursor = svg.querySelector('.cursor');
    cursor.setAttribute('x1', at);
    cursor.setAttribute('x2', at);
    const tip = fig.querySelector('.tip');
    tip.textContent = '';
    const head = document.createElement('b');
    head.textContent = when(t0 + at / W * (t1 - t0), t1 - t0);
    tip.append(head);
    rows.forEach(r => { const d = document.createElement('span'); d.textContent = r; tip.append(d); });
    const plot = svg.parentElement.getBoundingClientRect();
    const left = at / W * plot.width;
    tip.classList.toggle('left', left > plot.width * 0.6);
    tip.style.left = left + 'px';
    fig.classList.add('hover');
  });
  document.addEventListener('pointerleave', hide, true);
})();
