// Date and time on Overview, from the browser's clock and language. Redrawn when the minute changes.
(() => {
  function tick() {
    const t = document.getElementById('clock-time');
    const d = document.getElementById('clock-date');
    if (t && d) {
      const now = new Date();
      t.textContent = now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
      t.dateTime = now.toISOString();
      d.textContent = now.toLocaleDateString([], { weekday: 'long', day: 'numeric', month: 'long' });
    }
    setTimeout(tick, 60000 - (Date.now() % 60000) + 50);
  }
  document.addEventListener('DOMContentLoaded', tick);
})();
