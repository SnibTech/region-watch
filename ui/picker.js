// One of these sheets covers each monitor. Dragging a rectangle on any of them picks the region.
const { invoke } = window.__TAURI__.core;
const box = document.getElementById('box');
const size = document.getElementById('size');
const dim = document.getElementById('dim');
let start = null;
let done = false;

// Linux: the sheet shows a picture of the screen as it was, because a see-through window
// is not drawn everywhere. Elsewhere there is none and the real screen shows through.
invoke('picker_backdrop').then((picture) => {
  if (picture) document.body.style.background = `#000 url("${picture}") 0 0 / 100% 100% no-repeat`;
}).catch(() => {});

const rect = (e) => ({
  left: Math.min(start.x, e.clientX),
  top: Math.min(start.y, e.clientY),
  width: Math.abs(e.clientX - start.x),
  height: Math.abs(e.clientY - start.y),
});

function cancel() {
  if (done) return;
  done = true;
  invoke('picker_cancel');
}

window.addEventListener('mousedown', (e) => {
  if (e.button !== 0) return cancel();
  start = { x: e.clientX, y: e.clientY };
  dim.hidden = true; // the box's own shadow dims everything around it from here on
  box.hidden = false;
  size.hidden = false;
  document.getElementById('hint').hidden = true;
  draw(e);
});

function draw(e) {
  const r = rect(e);
  const ratio = window.devicePixelRatio;
  Object.assign(box.style, { left: r.left + 'px', top: r.top + 'px', width: r.width + 'px', height: r.height + 'px' });
  size.textContent = Math.round(r.width * ratio) + ' × ' + Math.round(r.height * ratio);
  size.style.left = r.left + 'px';
  size.style.top = (r.top > 34 ? r.top - 30 : r.top + r.height + 8) + 'px';
}

window.addEventListener('mousemove', (e) => { if (start) draw(e); });

window.addEventListener('mouseup', (e) => {
  if (!start || done || e.button !== 0) return;
  const r = rect(e);
  const ratio = window.devicePixelRatio;
  const px = { x: Math.round(r.left * ratio), y: Math.round(r.top * ratio), w: Math.round(r.width * ratio), h: Math.round(r.height * ratio) };
  if (px.w < 8 || px.h < 8) { // a click, not a drag: start over
    start = null;
    box.hidden = true;
    size.hidden = true;
    dim.hidden = false;
    document.getElementById('hint').hidden = false;
    return;
  }
  done = true;
  invoke('picker_done', px);
});

window.addEventListener('keydown', (e) => { if (e.key === 'Escape') cancel(); });
window.addEventListener('contextmenu', (e) => e.preventDefault());
