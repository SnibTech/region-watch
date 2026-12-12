// The page that pairs a browser (src-tauri/remote/pair.html and pair.ts) and its camera:
// the real page and script in jsdom, with stand-ins for what a browser brings (the camera,
// the reader of codes, the computer's answer). Each case is a fresh page; every one must
// say KEPT. What the reader itself reads is tested in tests/scan/run.mts.
// Part of `npm run check`; alone: node tests/pair/run.mts
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Script } from 'node:vm';
import { transformSync } from 'esbuild';
import { JSDOM, VirtualConsole } from 'jsdom';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', '..');
const html = readFileSync(join(root, 'src-tauri', 'remote', 'pair.html'), 'utf8').replace(/<script[^>]*><\/script>/g, '');
const script = transformSync(readFileSync(join(root, 'src-tauri', 'remote', 'pair.ts'), 'utf8'), { loader: 'ts', target: 'es2022', charset: 'utf8', tsconfigRaw: '{}' }).code;
const CODE = '0123456789abcdef0123456789abcdef';
const ADDRESS = `https://pc.example.ts.net:8443/5ec2e70b/#pair=${CODE}`;
const wait = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));

type Setting = {
  /** opened over https (or on the computer itself) */
  safe?: boolean;
  /** the browser gives pages a camera at all */
  camera?: boolean;
  /** the camera refuses with this error's name */
  refuses?: string;
  /** the browser's own reader, and the kinds of code it knows */
  own?: string[];
  /** qr.js does not arrive */
  noReader?: boolean;
  /** the camera takes this long to answer */
  slow?: number;
};

/** A page in a browser as `setting` says, and what it did. */
function page(setting: Setting): {
  dom: JSDOM;
  text: (selector: string) => string;
  shown: (selector: string) => boolean;
  press: (selector: string) => void;
  /** what the camera shows next, one picture after another */
  sees: Array<string | null>;
  asked: () => number;
  stopped: () => number;
  fetched: string[];
  posted: string[];
  hide: () => void;
} {
  const dom = new JSDOM(html, { runScripts: 'outside-only', pretendToBeVisual: true, url: 'https://pc.example.ts.net:8443/5ec2e70b/', virtualConsole: new VirtualConsole() });
  const win = dom.window;
  const sees: Array<string | null> = [];
  const fetched: string[] = [];
  const posted: string[] = [];
  let asked = 0;
  let stopped = 0;
  let hidden = false;
  const give = (on: object, name: string, value: unknown): void => { Object.defineProperty(on, name, { value, configurable: true, writable: true }); };
  give(win, 'isSecureContext', setting.safe ?? true);
  if (setting.camera ?? true) {
    give(win.navigator, 'mediaDevices', {
      getUserMedia: async (): Promise<object> => {
        asked++;
        if (setting.slow) await wait(setting.slow);
        if (setting.refuses) throw new win.DOMException('no', setting.refuses);
        return { getTracks: () => [{ stop: (): void => { stopped++; } }] };
      },
    });
  }
  if (setting.own) {
    const formats = setting.own;
    give(win, 'BarcodeDetector', class {
      static getSupportedFormats(): Promise<string[]> { return Promise.resolve(formats); }
      detect(): Promise<Array<{ rawValue: string }>> {
        const next = sees.shift();
        return Promise.resolve(next ? [{ rawValue: next }] : []);
      }
    });
  }
  give(win, 'fakeRead', (): string | null => sees.shift() ?? null);
  give(win, 'fetch', (_url: string, init?: { body?: string }): Promise<object> => {
    posted.push(init?.body ?? '');
    return Promise.resolve({ ok: false, status: 400, clone: () => ({ text: (): Promise<string> => Promise.resolve('') }) });
  });
  Object.defineProperty(win.document, 'hidden', { get: () => hidden, configurable: true });
  give(win.HTMLMediaElement.prototype, 'play', (): Promise<void> => Promise.resolve());
  Object.defineProperty(win.HTMLMediaElement.prototype, 'readyState', { get: () => 4, configurable: true });
  Object.defineProperty(win.HTMLVideoElement.prototype, 'videoWidth', { get: () => 640, configurable: true });
  Object.defineProperty(win.HTMLVideoElement.prototype, 'videoHeight', { get: () => 480, configurable: true });
  give(win.HTMLCanvasElement.prototype, 'getContext', () => ({ drawImage: (): void => {}, getImageData: () => ({ data: new Uint8ClampedArray(4) }) }));
  const context = dom.getInternalVMContext();
  // a script the page adds is fetched from the computer: here it arrives, or does not
  give(win.document.head, 'append', (node: unknown): void => {
    if (!(node instanceof win.HTMLScriptElement)) return;
    fetched.push(node.getAttribute('src') ?? '');
    setTimeout(() => {
      if (setting.noReader) { node.dispatchEvent(new win.Event('error')); return; }
      new Script('scanWith.read = window.fakeRead;').runInContext(context);
      node.dispatchEvent(new win.Event('load'));
    }, 5);
  });
  new Script(script, { filename: 'pair.ts' }).runInContext(context);
  const one = (selector: string): Element => {
    const found = win.document.querySelector(selector);
    if (!found) throw new Error(`the page has no ${selector}`);
    return found;
  };
  return {
    dom,
    text: (selector) => one(selector).textContent,
    // shown: neither it nor anything it is in is hidden
    shown: (selector) => one(selector).closest('[hidden]') === null,
    press: (selector) => { one(selector).dispatchEvent(new win.Event('click', { bubbles: true })); },
    sees,
    asked: () => asked,
    stopped: () => stopped,
    fetched,
    posted,
    hide: () => { hidden = true; win.document.dispatchEvent(new win.Event('visibilitychange')); },
  };
}

const said: string[] = [];
const keep = (name: string, ...facts: Array<[string, boolean]>): void => {
  const wrong = facts.filter(([, held]) => !held).map(([what]) => what);
  said.push(wrong.length ? `LOST  ${name}: ${wrong.join('; ')}` : `KEPT  ${name}`);
};

{
  const p = page({ safe: false });
  keep('S1 a page not opened over https: no button, and why in a line; pasting stays',
    ['the button is not shown', !p.shown('#scan-go')],
    ['it says https', p.text('#scan-say').includes('https')],
    ['the paste field is there', p.shown('#pair-code')]);
  p.dom.window.close();
}
{
  const p = page({ camera: false });
  keep('S2 a browser that gives pages no camera: nothing about scanning is shown', ['hidden', !p.shown('#scan')], ['pasting stays', p.shown('#pair-code')]);
  p.dom.window.close();
}
{
  const p = page({});
  await wait(30);
  keep('S3 the button is offered, and nothing is asked or fetched before it is pressed',
    ['the button is shown', p.shown('#scan-go')],
    ['the picture is not', !p.shown('#scan-view')],
    ['the camera was not asked for', p.asked() === 0],
    ['the reader was not fetched', p.fetched.length === 0]);
  p.dom.window.close();
}
for (const [name, error, word] of [['S4 the camera is refused', 'NotAllowedError', 'not allowed'], ['S5 there is no camera', 'NotFoundError', 'no camera'], ['S6 the camera is in use', 'NotReadableError', 'in use'], ['S7 something else went wrong', 'TypeError', 'could not be started']] as const) {
  const p = page({ refuses: error });
  p.press('#scan-go');
  await wait(60);
  keep(`${name}: plain words, and the button is back for another try`,
    [`it says "${word}" (said: ${p.text('#scan-say')})`, p.text('#scan-say').includes(word)],
    ['the button is shown and can be pressed', p.shown('#scan-go') && !p.dom.window.document.querySelector('#scan-go:disabled')],
    ['the picture is not shown', !p.shown('#scan-view')],
    ['pasting stays', p.shown('#pair-code')]);
  p.dom.window.close();
}
{
  const p = page({});
  p.press('#scan-go');
  await wait(60);
  const live = p.shown('#scan-view') && p.shown('#scan-stop') && !p.shown('#scan-go');
  const fetched = p.fetched.join();
  p.sees.push(null, 'https://example.com/somewhere', null);
  await wait(700);
  const quiet = p.text('#scan-say');
  const still = p.shown('#scan-view') && p.stopped() === 0 && p.posted.length === 0;
  p.sees.push(ADDRESS);
  await wait(400);
  keep('S8 a scan: the picture is shown, another code is passed over with a line, the pairing address pairs and the camera stops',
    ['the picture and Stop are shown, the button is not', live],
    [`the reader was fetched from the computer (${fetched})`, fetched === 'qr.js'],
    [`a code that is no pairing address gets a quiet line (said: ${quiet})`, quiet.includes('not a pairing address')],
    ['and the camera goes on looking', still],
    ['the camera is stopped after the pairing address', p.stopped() === 1],
    ['the picture is gone', !p.shown('#scan-view')],
    [`the code alone is sent, once (${p.posted.join()})`, p.posted.length === 1 && p.posted[0] === JSON.stringify({ code: CODE })],
    ['after the computer said no, the button can be pressed again', p.shown('#scan-go') && !p.dom.window.document.querySelector('#scan-go:disabled')]);
  p.dom.window.close();
}
{
  const p = page({ own: ['qr_code', 'ean_13'] });
  p.press('#scan-go');
  await wait(60);
  p.sees.push(ADDRESS);
  await wait(400);
  keep('S9 a browser with its own reader of QR codes: that one is used, and nothing more is fetched',
    ['nothing fetched', p.fetched.length === 0],
    ['paired', p.posted[0] === JSON.stringify({ code: CODE })],
    ['the camera is stopped', p.stopped() === 1]);
  p.dom.window.close();
}
{
  const p = page({ own: ['ean_13'] });
  p.press('#scan-go');
  await wait(60);
  keep('S10 a browser whose own reader does not know QR codes: the reader from the computer', ['fetched', p.fetched.join() === 'qr.js'], ['the picture is shown', p.shown('#scan-view')]);
  p.dom.window.close();
}
{
  const p = page({});
  p.press('#scan-go');
  await wait(60);
  p.press('#scan-stop');
  const then = p.stopped();
  p.sees.push(ADDRESS);
  await wait(400);
  keep('S11 Stop: the camera is off, the button is back, and nothing is read after it',
    ['the camera is stopped', then === 1],
    ['the button is shown, the picture is not', p.shown('#scan-go') && !p.shown('#scan-view')],
    ['nothing was sent', p.posted.length === 0]);
  p.dom.window.close();
}
{
  const p = page({});
  p.press('#scan-go');
  await wait(60);
  p.hide();
  keep('S12 the page is hidden (another app, the screen off): the camera is off', ['stopped', p.stopped() === 1], ['the button is back', p.shown('#scan-go')]);
  p.dom.window.close();
}
{
  const p = page({});
  p.press('#scan-go');
  await wait(60);
  p.dom.window.dispatchEvent(new p.dom.window.Event('pagehide'));
  keep('S13 the page is left: the camera is off', ['stopped', p.stopped() === 1]);
  p.dom.window.close();
}
{
  const p = page({ noReader: true });
  p.press('#scan-go');
  await wait(60);
  keep('S14 the reader does not arrive: said plainly, and the camera is never asked for',
    [`it says so (said: ${p.text('#scan-say')})`, p.text('#scan-say').includes('did not load')],
    ['the camera was not asked for', p.asked() === 0],
    ['the button is back', p.shown('#scan-go')]);
  p.dom.window.close();
}
{
  const p = page({ slow: 80 });
  p.press('#scan-go');
  await wait(30);
  p.hide();
  await wait(120);
  keep('S15 hidden while the browser was still asking: the camera that then comes is turned off at once', ['stopped', p.stopped() === 1], ['no picture', !p.shown('#scan-view')]);
  p.dom.window.close();
}

const lost = said.filter((line) => !line.startsWith('KEPT'));
if (process.argv.includes('--all') || lost.length) console.log(said.join('\n'));
console.log(`pair: ${String(said.length - lost.length)} of ${String(said.length)} cases kept`);
process.exit(lost.length ? 1 : 0);
