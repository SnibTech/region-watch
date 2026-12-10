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
// A part of one window is picked, not of the screen: `full` is where the whole window's
// picture lies and `bounds` the part of it that can be picked, in CSS pixels; `large` when
// the picture is in a window of its own and not on the window's place.
let win = null;
const shot = document.getElementById('shot');
const frame = document.getElementById('frame');
const place = (el, r) => Object.assign(el.style, { left: r.left + 'px', top: r.top + 'px', width: r.width + 'px', height: r.height + 'px' });
// where the box may be: the window's part, or all of the sheet
// (a window whose picture is not laid out yet has nothing that can be picked)
const limits = () => (win && !win.bounds ? { left: 0, top: 0, right: -1, bottom: -1 } : win ? { left: win.bounds.left, top: win.bounds.top, right: win.bounds.left + win.bounds.width, bottom: win.bounds.top + win.bounds.height } : { left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight });
// the box as shares of the whole window, and back
const share = (r) => [(r.left - win.full.left) / win.full.width, (r.top - win.full.top) / win.full.height, r.width / win.full.width, r.height / win.full.height];
const unshare = (a) => ({ left: win.full.left + a[0] * win.full.width, top: win.full.top + a[1] * win.full.height, width: a[2] * win.full.width, height: a[3] * win.full.height });

// The large picture fills its window as far as its shape allows, and no larger than it is.
function layOut() {
  const kept = sel && win.full.width ? share(sel) : null;
  const ratio = window.devicePixelRatio;
  const fit = Math.min(window.innerWidth / shot.naturalWidth, window.innerHeight / shot.naturalHeight, 1 / ratio);
  const [width, height] = [shot.naturalWidth * fit, shot.naturalHeight * fit];
  win.full = win.bounds = { left: (window.innerWidth - width) / 2, top: (window.innerHeight - height) / 2, width, height };
  place(shot, win.full);
  place(frame, win.bounds);
  if (kept) sel = unshare(kept);
  draw();
}

invoke('picker_window').then((info) => {
  if (!info) return;
  const ratio = window.devicePixelRatio;
  const css = (r) => ({ left: r[0] / ratio, top: r[1] / ratio, width: r[2] / ratio, height: r[3] / ratio });
  win = { large: !info.full, full: info.full ? css(info.full) : { left: 0, top: 0, width: 0, height: 0 }, bounds: info.bounds ? css(info.bounds) : null };
  changing = !!info.area;
  const words = changing ? 'Drag the box to move it, its edges to resize it, or drag elsewhere for a new one. Arrow keys nudge it. <b>Enter</b> takes it, <b>Esc</b> cancels.'
    : 'Drag over the part of the window to watch. <b>Esc</b> or right-click cancels.';
  hint.innerHTML = words + (info.clipped ? '<br>Part of the window is off this screen: only what shows here can be picked.' : '');
  dim.hidden = true;
  shot.onload = () => {
    shot.hidden = frame.hidden = false;
    if (win.large) {
      document.body.classList.add('large');
      layOut();
      window.addEventListener('resize', layOut);
    } else {
      // The picture at its own size from the window's corner: what the system says a
      // window measures can be a few pixels off its picture, and nothing is stretched.
      const f = { left: win.full.left, top: win.full.top, width: shot.naturalWidth / ratio, height: shot.naturalHeight / ratio };
      const b = win.bounds;
      const [right, bottom] = [Math.min(b.left + b.width, f.left + f.width), Math.min(b.top + b.height, f.top + f.height)];
      win.full = f;
      win.bounds = { left: Math.max(b.left, f.left), top: Math.max(b.top, f.top), width: right - Math.max(b.left, f.left), height: bottom - Math.max(b.top, f.top) };
      place(shot, win.full);
      place(frame, win.bounds);
    }
    if (info.area) sel = clamp(unshare(info.area));
    draw();
  };
  shot.src = info.picture;
}).catch(() => {});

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
  if (win) return; // a window's part: settled above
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
  const l = limits();
  const width = Math.min(Math.max(r.width, 1), l.right - l.left);
  const height = Math.min(Math.max(r.height, 1), l.bottom - l.top);
  return { left: Math.min(Math.max(r.left, l.left), l.right - width), top: Math.min(Math.max(r.top, l.top), l.bottom - height), width, height };
}

function pixels(r) {
  // of a window: in the pixels of its picture, whatever size it is shown at
  if (win && win.full.width) return { x: 0, y: 0, w: Math.round(r.width / win.full.width * shot.naturalWidth), h: Math.round(r.height / win.full.height * shot.naturalHeight) };
  const ratio = window.devicePixelRatio;
  return { x: Math.round(r.left * ratio), y: Math.round(r.top * ratio), w: Math.round(r.width * ratio), h: Math.round(r.height * ratio) };
}

function draw() {
  const shown = !!sel;
  box.hidden = !shown;
  size.hidden = !shown;
  dim.hidden = shown || !!win; // the box's own shadow dims everything around it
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
  if (win) return invoke('picker_done_window', { area: share(sel) });
  invoke('picker_done', px);
}

// The box while the mouse drags: a new one from where it went down, the old one moved, or
// one of its edges or corners pulled.
function dragged(e) {
  const dx = e.clientX - drag.x;
  const dy = e.clientY - drag.y;
  const f = drag.from;
  const l = limits();
  if (drag.kind === 'new') {
    const x = Math.min(Math.max(e.clientX, l.left), l.right);
    const y = Math.min(Math.max(e.clientY, l.top), l.bottom);
    return { left: Math.min(drag.x, x), top: Math.min(drag.y, y), width: Math.abs(x - drag.x), height: Math.abs(y - drag.y) };
  }
  if (drag.kind === 'move') return clamp({ ...f, left: f.left + dx, top: f.top + dy });
  let { left, top } = f;
  let right = f.left + f.width;
  let bottom = f.top + f.height;
  const least = 8 / window.devicePixelRatio;
  if (drag.kind.includes('w')) left = Math.min(Math.max(f.left + dx, l.left), right - least);
  if (drag.kind.includes('e')) right = Math.max(Math.min(right + dx, l.right), left + least);
  if (drag.kind.includes('n')) top = Math.min(Math.max(f.top + dy, l.top), bottom - least);
  if (drag.kind.includes('s')) bottom = Math.max(Math.min(bottom + dy, l.bottom), top + least);
  return { left, top, width: right - left, height: bottom - top };
}

window.addEventListener('mousedown', (e) => {
  if (e.button !== 0) return cancel();
  if (e.target === use) return;
  const handle = e.target.dataset.h;
  const kind = changing && sel && handle ? handle : changing && sel && e.target === box ? 'move' : 'new';
  // of a window, a new box starts on the window: outside it there is nothing to pick
  const l = limits();
  if (kind === 'new' && (e.clientX < l.left || e.clientX > l.right || e.clientY < l.top || e.clientY > l.bottom)) return;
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
