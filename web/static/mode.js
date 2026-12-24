try {
  const mode = localStorage.getItem('ttf.mode.v1');
  document.documentElement.dataset.mode = mode === 'light' || mode === 'dark'
    ? mode : matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
} catch {}
