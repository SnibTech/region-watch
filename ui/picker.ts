// One of these sheets covers each monitor. Dragging a rectangle on any of them picks the
// region. When an area is being changed, the sheet it is on opens with that box drawn: it
// can be moved, resized by its edges and corners, nudged with the arrow keys, or replaced
// by dragging a new one, and Enter (or the button) takes it.
import type { OnSheet } from './types/rust.ts';

/// A box on the sheet, in CSS pixels.
interface Box { left: number; top: number; width: number; height: number }
/// A box as shares of the whole window: left, top, width, height.
type Share = [number, number, number, number];
/// What the mouse is doing: a new box, the box moved, or the edge or corner (n, s, w, e,
/// nw, ...) that is pulled; where it went down, and the box as it was then.
interface Drag { kind: string; x: number; y: number; from: Box | null }
interface Win { large: boolean; full: Box; bounds: Box | null }

/// An element the page is written with: without it the page is not this page.
function part<T extends HTMLElement>(id: string, kind: new () => T): T {
  const found = document.getElementById(id);
  if (!(found instanceof kind)) throw new Error(`The page has no #${id}.`);
  return found;
}

const { invoke } = window.__TAURI__.core;
const { emit, listen } = window.__TAURI__.event;
const box = part('box', HTMLDivElement);
const size = part('size', HTMLDivElement);
const dim = part('dim', HTMLDivElement);
const hint = part('hint', HTMLDivElement);
const use = part('use', HTMLButtonElement);
const me = Math.random().toString(36).slice(2);
let changing = false; // an area is being changed: nothing is taken before Enter
let sel: Box | null = null; // the box, in CSS pixels of this sheet
let drag: Drag | null = null; // what the mouse is doing
let done = false;
// A part of one window is picked, not of the screen: `full` is where the whole window's
// picture lies and `bounds` the part of it that can be picked, in CSS pixels; `large` when
// the picture is in a window of its own and not on the window's place.
let win: Win | null = null;
const shot = part('shot', HTMLImageElement);
const frame = part('frame', HTMLDivElement);
const px = (n: number): string => String(n) + 'px';
const place = (el: HTMLElement, r: Box): void => { Object.assign(el.style, { left: px(r.left), top: px(r.top), width: px(r.width), height: px(r.height) }); };
// where the box may be: the window's part, or all of the sheet
// (a window whose picture is not laid out yet has nothing that can be picked)
function limits(): { left: number; top: number; right: number; bottom: number } {
  if (!win) return { left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight };
  const b = win.bounds;
  return b ? { left: b.left, top: b.top, right: b.left + b.width, bottom: b.top + b.height } : { left: 0, top: 0, right: -1, bottom: -1 };
}
// the box as shares of the whole window, and back
const share = (full: Box, r: Box): Share => [(r.left - full.left) / full.width, (r.top - full.top) / full.height, r.width / full.width, r.height / full.height];
const unshare = (full: Box, a: Share): Box => ({ left: full.left + a[0] * full.width, top: full.top + a[1] * full.height, width: a[2] * full.width, height: a[3] * full.height });

// The large picture fills its window as far as its shape allows, and no larger than it is.
let words = 0; // the height the words take above the large picture
function layOut(): void {
  if (!win) return;
  const kept = sel && win.full.width ? share(win.full, sel) : null;
  const ratio = window.devicePixelRatio;
  // the words have a strip of their own above the picture (as high as they are when shown)
  if (!hint.hidden) words = hint.getBoundingClientRect().bottom + 8;
  const room = Math.max(window.innerHeight - words, 1);
  const fit = Math.min(window.innerWidth / shot.naturalWidth, room / shot.naturalHeight, 1 / ratio);
  const [width, height] = [shot.naturalWidth * fit, shot.naturalHeight * fit];
  const all = { left: (window.innerWidth - width) / 2, top: words + (room - height) / 2, width, height };
  win.full = win.bounds = all;
  place(shot, all);
  place(frame, all);
  if (kept) sel = unshare(win.full, kept);
  draw();
}

invoke('picker_window').then((info) => {
  if (!info) return;
  const ratio = window.devicePixelRatio;
  const css = (r: Share): Box => ({ left: r[0] / ratio, top: r[1] / ratio, width: r[2] / ratio, height: r[3] / ratio });
  const of: Win = { large: !info.full, full: info.full ? css(info.full) : { left: 0, top: 0, width: 0, height: 0 }, bounds: info.bounds ? css(info.bounds) : null };
  win = of;
  changing = !!info.area;
  const words = changing ? 'Drag the box to move it, its edges to resize it, or drag elsewhere for a new one. Arrow keys nudge it. <b>Enter</b> takes it, <b>Esc</b> cancels.'
    : 'Drag over the part of the window to watch. <b>Esc</b> or right-click cancels.';
  hint.innerHTML = words + (info.clipped ? '<br>Part of the window is off this screen: only what shows here can be picked.' : '');
  dim.hidden = true;
  shot.onload = () => {
    shot.hidden = frame.hidden = false;
    if (of.large) {
      document.body.classList.add('large');
      layOut();
      window.addEventListener('resize', layOut);
    } else if (of.bounds) {
      // The picture at its own size from the window's corner: what the system says a
      // window measures can be a few pixels off its picture, and nothing is stretched.
      const f = { left: of.full.left, top: of.full.top, width: shot.naturalWidth / ratio, height: shot.naturalHeight / ratio };
      const b = of.bounds;
      const [right, bottom] = [Math.min(b.left + b.width, f.left + f.width), Math.min(b.top + b.height, f.top + f.height)];
      of.full = f;
      of.bounds = { left: Math.max(b.left, f.left), top: Math.max(b.top, f.top), width: right - Math.max(b.left, f.left), height: bottom - Math.max(b.top, f.top) };
      place(shot, of.full);
      place(frame, of.bounds);
    }
    if (info.area) sel = clamp(unshare(of.full, info.area));
    draw();
  };
  shot.src = info.picture;
}).catch(() => undefined);

// Linux: the sheet shows a picture of the screen as it was, because a see-through window
// is not drawn everywhere. Elsewhere there is none and the real screen shows through.
invoke('picker_backdrop').then((picture) => {
  if (picture) document.body.style.background = `#000 url("${picture}") 0 0 / 100% 100% no-repeat`;
}).catch(() => undefined);

invoke('picker_current').then((now) => {
  if (!now) return;
  const ratio = window.devicePixelRatio;
  sel = clamp({ left: now.x / ratio, top: now.y / ratio, width: now.w / ratio, height: now.h / ratio });
  draw();
}).catch(() => undefined);
// Every sheet knows whether an area is being changed, also the ones the box is not on.
invoke('picker_changing').then((yes) => {
  if (win) return; // a window's part: settled above
  changing = yes;
  if (changing) hint.innerHTML = 'Drag the box to move it, its edges to resize it, or drag elsewhere for a new one. Arrow keys nudge it. <b>Enter</b> takes it, <b>Esc</b> cancels.';
  draw();
}).catch(() => undefined);
// One box at a time: a box started on another monitor's sheet takes the place of this one.
void listen('picker-took', ({ payload }) => {
  if (payload === me || done) return;
  sel = null;
  drag = null;
  draw();
});

function clamp(r: Box): Box {
  const l = limits();
  const width = Math.min(Math.max(r.width, 1), l.right - l.left);
  const height = Math.min(Math.max(r.height, 1), l.bottom - l.top);
  return { left: Math.min(Math.max(r.left, l.left), l.right - width), top: Math.min(Math.max(r.top, l.top), l.bottom - height), width, height };
}

function pixels(r: Box): OnSheet {
  // of a window: in the pixels of its picture, whatever size it is shown at
  if (win?.full.width) return { x: 0, y: 0, w: Math.round(r.width / win.full.width * shot.naturalWidth), h: Math.round(r.height / win.full.height * shot.naturalHeight) };
  const ratio = window.devicePixelRatio;
  return { x: Math.round(r.left * ratio), y: Math.round(r.top * ratio), w: Math.round(r.width * ratio), h: Math.round(r.height * ratio) };
}

function draw(): void {
  const shown = !!sel;
  box.hidden = !shown;
  size.hidden = !shown;
  dim.hidden = shown || !!win; // the box's own shadow dims everything around it
  hint.hidden = shown && !changing;
  use.hidden = !(shown && changing && !drag);
  box.classList.toggle('held', shown && changing);
  if (!sel) return;
  const is = pixels(sel);
  place(box, sel);
  size.textContent = String(is.w) + ' × ' + String(is.h);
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
  size.style.left = px(left);
  size.style.top = px(above ? sel.top - 40 : Math.min(sel.top + sel.height + 8, window.innerHeight - 40));
  use.style.left = px(left + size.offsetWidth + 8);
  use.style.top = size.style.top;
}

function cancel(): void {
  if (done) return;
  done = true;
  void invoke('picker_cancel', { pick: null });
}

function take(): void {
  if (done || !sel) return;
  const is = pixels(sel);
  if (is.w < 8 || is.h < 8) return;
  done = true;
  if (win) void invoke('picker_done_window', { area: share(win.full, sel) });
  else void invoke('picker_done', is);
}

// The box while the mouse drags: a new one from where it went down, the old one moved, or
// one of its edges or corners pulled.
function dragged(drag: Drag, e: MouseEvent): Box {
  const dx = e.clientX - drag.x;
  const dy = e.clientY - drag.y;
  const f = drag.from;
  const l = limits();
  // (only a new box starts without one that was there)
  if (drag.kind === 'new' || !f) {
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
  if (e.button !== 0) {
    cancel();
    return;
  }
  if (e.target === use) return;
  const handle = e.target instanceof HTMLElement ? e.target.dataset['h'] : undefined;
  const kind = changing && sel && handle ? handle : changing && sel && e.target === box ? 'move' : 'new';
  // of a window, a new box starts on the window: outside it there is nothing to pick
  const l = limits();
  if (kind === 'new' && (e.clientX < l.left || e.clientX > l.right || e.clientY < l.top || e.clientY > l.bottom)) return;
  drag = { kind, x: e.clientX, y: e.clientY, from: sel };
  if (kind === 'new') {
    void emit('picker-took', me);
    sel = { left: e.clientX, top: e.clientY, width: 0, height: 0 };
  }
  e.preventDefault();
  draw();
});

window.addEventListener('mousemove', (e) => {
  if (!drag) return;
  sel = dragged(drag, e);
  draw();
});

window.addEventListener('mouseup', (e) => {
  if (!drag || done || e.button !== 0) return;
  const was = drag;
  const now = dragged(was, e);
  sel = now;
  drag = null;
  const is = pixels(now);
  if (was.kind === 'new' && (is.w < 8 || is.h < 8)) sel = changing ? was.from : null; // a click, not a drag
  draw();
  if (!changing && sel) take();
});

use.addEventListener('click', take);

window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') {
    cancel();
    return;
  }
  if (!changing || !sel || drag) return;
  if (e.key === 'Enter') {
    take();
    return;
  }
  const step = (e.shiftKey ? 10 : 1) / window.devicePixelRatio;
  const steps: Partial<Record<string, [number, number]>> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] };
  const by = steps[e.key];
  if (!by) return;
  e.preventDefault();
  sel = clamp({ ...sel, left: sel.left + by[0], top: sel.top + by[1] });
  draw();
});
window.addEventListener('contextmenu', (e) => { e.preventDefault(); });
