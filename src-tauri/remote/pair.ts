// What a browser that is not paired gets. The code comes after the "#" of the address the
// computer shows, so it is never part of a request's address: it is taken out of the address
// bar at once and handed in with one POST. The computer answers with a cookie that scripts
// cannot read, and from then on this address shows the real page.
function part<T extends Element>(sel: string, kind: new () => T): T {
  const found = document.querySelector(sel);
  if (!(found instanceof kind)) throw new Error(`The page has no ${sel}.`);
  return found;
}
const go = part('#pair-go', HTMLButtonElement);
const field = part('#pair-code', HTMLInputElement);
const say = (text: string): void => { part('#pair-say', HTMLElement).textContent = text; };
// the code out of what was scanned or pasted: 32 hex digits, alone or after "pair="
const codeIn = (text: string): string => /(?:^|pair=)([0-9a-f]{32})$/i.exec(text.trim())?.[1] ?? '';

async function pair(code: string): Promise<void> {
  go.disabled = true;
  scanGo.disabled = true;
  say('Pairing this browser…');
  try {
    const r = await fetch('api/pair', { method: 'POST', cache: 'no-store', headers: { 'Content-Type': 'application/json', 'X-Region-Watch': '1' }, body: JSON.stringify({ code }) });
    if (r.ok) { location.replace(location.pathname + location.search); return; }
    say(r.status === 429 ? 'Too many tries. Wait a minute, then press Pair a device in Settings on the computer for a new code.'
      : r.status === 403 && (await r.clone().text()).startsWith('Only') ? 'Only the owner of the computer can open this page.'
      : 'This code was used already or is too old. On the computer, open Settings and press Pair a device for a new one.');
  } catch {
    say('The computer did not answer. Check that it is on and that this device is signed in to Tailscale, then try again.');
  }
  go.disabled = false;
  scanGo.disabled = false;
}

// ---- reading the code with this device's camera
// The picture stays in this page: it is looked at for a QR code about seven times a second
// and thrown away; nothing of it is sent or kept. The browser's own reader is used where it
// has one that knows QR codes; elsewhere (Safari, Firefox, Chrome on Windows and Linux) the
// reader in qr.js, which is fetched from the computer when the camera is first asked for.
type CodeReader = { detect(picture: HTMLVideoElement): Promise<Array<{ rawValue: string }>> };
declare const BarcodeDetector: ((new (options: { formats: string[] }) => CodeReader) & { getSupportedFormats(): Promise<string[]> }) | undefined;
// qr.js puts its reader here when it has loaded
const scanWith: { read: ((rgba: ArrayLike<number>, width: number, height: number) => string | null) | null } = { read: null };
const scanGo = part('#scan-go', HTMLButtonElement);
const scanLive = part('#scan-live', HTMLElement);
const scanView = part('#scan-view', HTMLVideoElement);
const scanSay = (text: string): void => { part('#scan-say', HTMLElement).textContent = text; };
const has = (thing: object, name: string): boolean => name in thing;
let scanning: MediaStream | null = null;
let browsersOwn: CodeReader | null = null;
let scanCanvas: HTMLCanvasElement | null = null;

async function ownReader(): Promise<CodeReader | null> {
  try {
    if (typeof BarcodeDetector === 'undefined' || !(await BarcodeDetector.getSupportedFormats()).includes('qr_code')) return null;
    return new BarcodeDetector({ formats: ['qr_code'] });
  } catch {
    return null;
  }
}
function fetchReader(): Promise<void> {
  if (scanWith.read) return Promise.resolve();
  return new Promise((done, failed) => {
    const script = document.createElement('script');
    script.src = 'qr.js';
    script.onload = (): void => { if (scanWith.read) done(); else failed(new Error('no reader')); };
    script.onerror = (): void => { failed(new Error('no reader')); };
    document.head.append(script);
  });
}
// why the camera did not start, in plain words
function scanWhy(e: unknown): string {
  const name = e instanceof DOMException ? e.name : '';
  if (name === 'NotAllowedError' || name === 'SecurityError') return 'The camera was not allowed. To allow it, open the settings of this site in the browser (the icon beside the address; on an iPhone also Settings, the browser, Camera), choose Allow for the camera, and press the button again. Or paste the address below.';
  if (name === 'NotFoundError' || name === 'OverconstrainedError') return 'This device has no camera the browser can use. Paste the pairing address below instead.';
  if (name === 'NotReadableError' || name === 'AbortError') return 'The camera is in use by another app or tab. Close that, then press the button again.';
  if (e instanceof Error && e.message === 'no reader') return 'The part that reads the code did not load. Check that the computer is on, then press the button again, or paste the address below.';
  return 'The camera could not be started. Paste the pairing address below instead.';
}
function scanStop(text: string): void {
  if (scanning) for (const track of scanning.getTracks()) track.stop();
  scanning = null;
  scanView.srcObject = null;
  scanLive.hidden = true;
  scanGo.hidden = false;
  scanGo.disabled = false;
  scanSay(text);
}
// the code in the camera's picture right now, read by qr.js from a copy no wider than 720
function scanRead(): string | null {
  const scale = Math.min(1, 720 / Math.max(scanView.videoWidth, scanView.videoHeight));
  const width = Math.round(scanView.videoWidth * scale);
  const height = Math.round(scanView.videoHeight * scale);
  scanCanvas ??= document.createElement('canvas');
  if (scanCanvas.width !== width || scanCanvas.height !== height) { scanCanvas.width = width; scanCanvas.height = height; }
  const pen = scanCanvas.getContext('2d', { willReadFrequently: true });
  if (!pen || !scanWith.read) return null;
  pen.drawImage(scanView, 0, 0, width, height);
  return scanWith.read(pen.getImageData(0, 0, width, height).data, width, height);
}
async function scanLook(mine: MediaStream): Promise<void> {
  for (;;) {
    await new Promise((r) => setTimeout(r, 150));
    if (scanning !== mine) return;
    if (scanView.readyState < 2 || !scanView.videoWidth) continue;
    let text: string | null = null;
    try {
      text = browsersOwn ? (await browsersOwn.detect(scanView))[0]?.rawValue ?? null : scanRead();
    } catch {
      // the browser's own reader gave up: the one from qr.js from here on
      browsersOwn = null;
      try { await fetchReader(); } catch (e) { if (scanning === mine) scanStop(scanWhy(e)); return; }
    }
    if (scanning !== mine) return;
    if (text === null) continue;
    const code = codeIn(text);
    if (code) { scanStop(''); void pair(code); return; }
    scanSay('That code is not a pairing address. Still looking…');
  }
}
async function scan(): Promise<void> {
  scanGo.disabled = true;
  scanSay('Starting the camera…');
  let stream: MediaStream;
  try {
    browsersOwn = await ownReader();
    if (!browsersOwn) await fetchReader();
    stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: { ideal: 'environment' } }, audio: false });
  } catch (e) {
    scanStop(scanWhy(e));
    return;
  }
  // left or hidden while the browser was asking: no camera kept on behind a hidden page
  if (document.hidden) { for (const track of stream.getTracks()) track.stop(); scanStop(''); return; }
  scanning = stream;
  scanView.srcObject = stream;
  scanGo.hidden = true;
  scanLive.hidden = false;
  scanSay('Point the camera at the code on the computer.');
  try { await scanView.play(); } catch { /* it starts by itself where the browser lets it */ }
  void scanLook(stream);
}
// offered only where it can work: a page opened safely (https, or on the computer itself)
// in a browser that gives pages the camera
if (window.isSecureContext && has(navigator, 'mediaDevices') && has(navigator.mediaDevices, 'getUserMedia')) {
  part('#scan', HTMLElement).hidden = false;
  scanGo.addEventListener('click', () => { void scan(); });
  part('#scan-stop', HTMLButtonElement).addEventListener('click', () => { scanStop(''); });
  document.addEventListener('visibilitychange', () => { if (document.hidden && scanning) scanStop(''); });
  window.addEventListener('pagehide', () => { if (scanning) scanStop(''); });
} else if (!window.isSecureContext) {
  part('#scan', HTMLElement).hidden = false;
  scanGo.hidden = true;
  scanSay('The camera can read the code only when this page is opened over https. Paste the pairing address below instead.');
}

part('#pair-form', HTMLFormElement).addEventListener('submit', (e) => {
  e.preventDefault();
  const code = codeIn(field.value);
  field.value = '';
  if (code) void pair(code); else say('That is not a pairing address. On the computer, open Settings, press Pair a device and copy the address shown there.');
});

const fromAddress = codeIn(location.hash.slice(1));
if (location.hash) history.replaceState(null, '', location.pathname + location.search);
if (fromAddress) void pair(fromAddress);
