// The outline of a watched area on the real screen, shown for a few seconds. What to show
// is handed over as `window.OUTLINE` when the window is made.
import type { Outline } from './types/rust.ts';

declare global {
  interface Window {
    OUTLINE?: Outline;
  }
}

const o: Partial<Outline> = window.OUTLINE ?? {};
document.body.classList.add(o.above ? 'above' : 'below');
const label = document.getElementById('name');
if (label) label.textContent = o.name ?? '';
