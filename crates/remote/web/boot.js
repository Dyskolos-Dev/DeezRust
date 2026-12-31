// A file lost on the way, on a weak Wi-Fi, would leave the logo there for ever: load again.
const waiting = setInterval(async () => {
  if (document.body.dataset.started) return clearInterval(waiting);
  try {
    const page = await fetch('/', { cache: 'no-store' });
    if (page.ok) location.reload();
  } catch {
    // Still out of reach: the next turn will tell.
  }
}, 6000);
