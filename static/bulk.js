// "Select all" box in the Installed table header: ticks or clears every app box (the list is swapped by htmx, so one delegated listener).
document.addEventListener('change', (e) => {
  const all = e.target;
  if (!(all instanceof HTMLInputElement) || all.id !== 'bulk-all') return;
  document.querySelectorAll('.bulk-pick').forEach((b) => { b.checked = all.checked; });
});
