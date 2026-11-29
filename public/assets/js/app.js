(() => {
  const root = document.documentElement;
  let saved = null;
  try {
    saved = localStorage.getItem('status-theme');
  } catch {
    // The theme still follows the system preference when storage is blocked.
  }
  const preferred = window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  root.dataset.theme = saved || preferred;

  document.querySelector('[data-theme-toggle]')?.addEventListener('click', () => {
    const next = root.dataset.theme === 'dark' ? 'light' : 'dark';
    root.dataset.theme = next;
    try {
      localStorage.setItem('status-theme', next);
    } catch {
      // Keep the selected theme for this page view when storage is blocked.
    }
  });

  let hash = window.location.hash.slice(1);
  try {
    hash = decodeURIComponent(hash);
  } catch {
    // Ignore malformed percent-encoding in an optional service link.
  }
  if (hash) {
    const service = document.getElementById(hash);
    if (service?.matches('[data-service]')) {
      document.body.classList.add('embedded-view');
      service.scrollIntoView({ block: 'start' });
    }
  }

  window.setTimeout(() => window.location.reload(), 60_000);
})();
