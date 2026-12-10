// One of these sheets covers each monitor. Dragging a rectangle on any of them picks the
// region. When an area is being changed, the sheet it is on opens with that box drawn: it
// can be moved, resized by its edges and corners, nudged with the arrow keys, or replaced
// by dragging a new one, and Enter (or the button) takes it.
const { invoke } = window.__TAURI__.core;
const { emit, listen } = window.__TAURI__.event;
const box = document.getElementById('box');
const size = document.getElementById('size');
const dim = document.getElementById('dim');
const hint = document.getElementById('hint');
const use = document.getElementById('use');
const me = Math.random().toString(36).slice(2);
let changing = false; // an area is being changed: nothing is taken before Enter
let sel = null; // the box, in CSS pixels of this sheet
let drag = null; // what the mouse is doing: { kind: 'new' | 'move' | handle name, x, y, from }
let done = false;

// Linux: the sheet shows a picture of the screen as it was, because a see-through window
// is not drawn everywhere. Elsewhere there is none and the real screen shows through.
invoke('picker_backdrop').then((picture) => {
  if (picture) document.body.style.background = `#000 url("${picture}") 0 0 / 100% 100% no-repeat`;
}).catch(() => {});

invoke('picker_current').then((now) => {
  if (!now) return;
  const ratio = window.devicePixelRatio;
  sel = clamp({ left: now.x / ratio, top: now.y / ratio, width: now.w / ratio, height: now.h / ratio });
  draw();
}).catch(() => {});
// Every sheet knows whether an area is being changed, also the ones the box is not on.
invoke('picker_changing').then((yes) => {
  changing = !!yes;
  if (changing) hint.innerHTML = 'Drag the box to move it, its edges to resize it, or drag elsewhere for a new one. Arrow keys nudge it. <b>Enter</b> takes it, <b>Esc</b> cancels.';
  draw();
}).catch(() => {});
// One box at a time: a box started on another monitor's sheet takes the place of this one.
listen('picker-took', ({ payload }) => {
  if (payload === me || done) return;
  sel = null;
  drag = null;
  draw();
});

function clamp(r) {
  const width = Math.min(Math.max(r.width, 1), window.innerWidth);
  const height = Math.min(Math.max(r.height, 1), window.innerHeight);
  return { left: Math.min(Math.max(r.left, 0), window.innerWidth - width), top: Math.min(Math.max(r.top, 0), window.innerHeight - height), width, height };
}

function pixels(r) {
  const ratio = window.devicePixelRatio;
  return { x: Math.round(r.left * ratio), y: Math.round(r.top * ratio), w: Math.round(r.width * ratio), h: Math.round(r.height * ratio) };
}

function draw() {
  const shown = !!sel;
  box.hidden = !shown;
  size.hidden = !shown;
  dim.hidden = shown; // the box's own shadow dims everything around it
  hint.hidden = shown && !changing;
  use.hidden = !(shown && changing && !drag);
  box.classList.toggle('held', shown && changing);
  if (!shown) return;
  const px = pixels(sel);
  Object.assign(box.style, { left: sel.left + 'px', top: sel.top + 'px', width: sel.width + 'px', height: sel.height + 'px' });
  size.textContent = px.w + ' × ' + px.h;
  // the words never lie on the box: with a box at the top of the screen they go to the bottom
  hint.classList.remove('low');
  if (!hint.hidden) {
    const h = hint.getBoundingClientRect();
    if (sel.top < h.bottom + 48 && sel.top + sel.height > h.top - 8 && sel.left < h.right + 8 && sel.left + sel.width > h.left - 8) hint.classList.add('low');
  }
  // the size and the button sit above the box, or below it at the top of the screen, and
  // stay on the screen at its right edge
  const wide = size.offsetWidth + (use.hidden ? 0 : use.offsetWidth + 8);
  const left = Math.max(4, Math.min(sel.left, window.innerWidth - wide - 4));
  const above = sel.top > 44;
  size.style.left = left + 'px';
  size.style.top = (above ? sel.top - 40 : Math.min(sel.top + sel.height + 8, window.innerHeight - 40)) + 'px';
  use.style.left = (left + size.offsetWidth + 8) + 'px';
  use.style.top = size.style.top;
}

function cancel() {
  if (done) return;
  done = true;
  invoke('picker_cancel');
}

function take() {
  if (done || !sel) return;
  const px = pixels(sel);
  if (px.w < 8 || px.h < 8) return;
  done = true;
  invoke('picker_done', px);
}

// The box while the mouse drags: a new one from where it went down, the old one moved, or
// one of its edges or corners pulled.
function dragged(e) {
  const dx = e.clientX - drag.x;
  const dy = e.clientY - drag.y;
  const f = drag.from;
  if (drag.kind === 'new') {
    const x = Math.min(Math.max(e.clientX, 0), window.innerWidth);
    const y = Math.min(Math.max(e.clientY, 0), window.innerHeight);
    return { left: Math.min(drag.x, x), top: Math.min(drag.y, y), width: Math.abs(x - drag.x), height: Math.abs(y - drag.y) };
  }
  if (drag.kind === 'move') return clamp({ ...f, left: f.left + dx, top: f.top + dy });
  let { left, top } = f;
  let right = f.left + f.width;
  let bottom = f.top + f.height;
  const least = 8 / window.devicePixelRatio;
  if (drag.kind.includes('w')) left = Math.min(Math.max(f.left + dx, 0), right - least);
  if (drag.kind.includes('e')) right = Math.max(Math.min(right + dx, window.innerWidth), left + least);
  if (drag.kind.includes('n')) top = Math.min(Math.max(f.top + dy, 0), bottom - least);
  if (drag.kind.includes('s')) bottom = Math.max(Math.min(bottom + dy, window.innerHeight), top + least);
  return { left, top, width: right - left, height: bottom - top };
}

window.addEventListener('mousedown', (e) => {
  if (e.button !== 0) return cancel();
  if (e.target === use) return;
  const handle = e.target.dataset.h;
  const kind = changing && sel && handle ? handle : changing && sel && e.target === box ? 'move' : 'new';
  drag = { kind, x: e.clientX, y: e.clientY, from: sel };
  if (kind === 'new') {
    emit('picker-took', me);
    sel = { left: e.clientX, top: e.clientY, width: 0, height: 0 };
  }
  e.preventDefault();
  draw();
});

window.addEventListener('mousemove', (e) => {
  if (!drag) return;
  sel = dragged(e);
  draw();
});

window.addEventListener('mouseup', (e) => {
  if (!drag || done || e.button !== 0) return;
  const was = drag;
  sel = dragged(e);
  drag = null;
  const px = pixels(sel);
  if (was.kind === 'new' && (px.w < 8 || px.h < 8)) sel = changing ? was.from : null; // a click, not a drag
  draw();
  if (!changing && sel) take();
});

use.addEventListener('click', take);

window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') return cancel();
  if (!changing || !sel || drag) return;
  if (e.key === 'Enter') return take();
  const step = (e.shiftKey ? 10 : 1) / window.devicePixelRatio;
  const by = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
  if (!by) return;
  e.preventDefault();
  sel = clamp({ ...sel, left: sel.left + by[0], top: sel.top + by[1] });
  draw();
});
window.addEventListener('contextmenu', (e) => e.preventDefault());
