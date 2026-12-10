// The outline of a watched area on the real screen, shown for a few seconds. What to show
// is handed over as `window.OUTLINE` when the window is made.
const o = window.OUTLINE || {};
document.body.classList.add(o.bar ? 'bar' : o.only ? 'only' : o.above ? 'above' : 'below');
document.getElementById('name').textContent = o.name || '';
