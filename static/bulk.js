// "Select all" box above the Installed list: ticks or clears every app box that the filter box leaves visible (the list is swapped by htmx, so one delegated listener).
document.addEventListener('change', (e) => {
  const all = e.target;
  if (!(all instanceof HTMLInputElement) || all.id !== 'bulk-all') return;
  document.querySelectorAll('.crow:not([hidden]) .bulk-pick').forEach((b) => { b.checked = all.checked; });
});
