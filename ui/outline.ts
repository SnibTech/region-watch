// The outline of a watched area on the real screen, shown for a few seconds. What to show
// is handed over as `window.OUTLINE` when the window is made.
const o: Outline = window.OUTLINE ?? {};
document.body.classList.add(o.bar ? 'bar' : o.only ? 'only' : o.above ? 'above' : 'below');
const label = document.getElementById('name');
if (label) label.textContent = o.name ?? '';
