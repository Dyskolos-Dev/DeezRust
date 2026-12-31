// Opened upright from its icon, an iPhone gives the page a height short of the status bar, and
// paints the rest flat. It gives the whole screen to a page that asks for 100vh, within a second.
if (navigator.standalone) {
  const { classList } = document.documentElement;
  classList.add('whole');
  // The keyboard pushes the page up, and may leave it there.
  addEventListener('focusout', () => setTimeout(() => {
    if (document.activeElement?.tagName !== 'INPUT') scrollTo(0, 0);
  }, 50));
  // If it did not, what is at the bottom must not stay out of sight.
  setTimeout(() => {
    const typing = document.activeElement?.tagName === 'INPUT';
    if (!typing && innerHeight < document.documentElement.offsetHeight - 1) classList.remove('whole');
  }, 4000);
}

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
