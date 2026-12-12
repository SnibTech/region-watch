// The reader of QR codes that the pairing page uses with the camera (src-tauri/remote/qr.ts)
// against codes the app itself makes (tests/scan/codes.json, written by the Rust test
// `the_codes_for_the_scan_test_are_the_apps`): each is drawn as a camera might see it,
// turned, tilted, blurred, unevenly lit, and must be read back as its text.
// Part of `npm run check`; alone: node tests/scan/run.mts
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Script, createContext } from 'node:vm';
import { transformSync } from 'esbuild';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', '..');
type Reader = (rgba: ArrayLike<number>, width: number, height: number) => string | null;
type Code = { text: string; size: number; squares: Uint8Array };

// the script as the page gets it, with the place it leaves its reader in
const source = transformSync(readFileSync(join(root, 'src-tauri', 'remote', 'qr.ts'), 'utf8'), { loader: 'ts', target: 'es2022', charset: 'utf8', tsconfigRaw: '{}' }).code;
const holder: { read: Reader | null } = { read: null };
new Script(`const scanWith = holder;\n${source}`, { filename: 'qr.ts' }).runInContext(createContext({ holder, TextDecoder, Uint8Array, Uint32Array, Math, Number, String, Array, Infinity, NaN }));
const reader = holder.read;
if (!reader) throw new Error('qr.ts did not leave its reader');
const read: Reader = reader;

function codes(): Code[] {
  const parsed: unknown = JSON.parse(readFileSync(join(here, 'codes.json'), 'utf8'));
  if (!Array.isArray(parsed)) throw new Error('codes.json is not a list');
  return parsed.map((one: unknown) => {
    if (typeof one !== 'object' || one === null || !('text' in one) || !('size' in one) || !('squares' in one) || typeof one.text !== 'string' || typeof one.size !== 'number' || typeof one.squares !== 'string') throw new Error('codes.json: a code is not text, size and squares');
    const squares = new Uint8Array(one.size * one.size);
    for (let i = 0; i < squares.length; i++) squares[i] = (parseInt(one.squares.charAt(i >> 2), 16) >> (3 - (i & 3))) & 1;
    return { text: one.text, size: one.size, squares };
  });
}

type View = {
  /** points of the picture per square */
  scale: number;
  /** turned by so many degrees */
  turn?: number;
  /** each corner pulled in by this share of the code's width, for a code seen at an angle */
  tilt?: [number, number, number, number];
  /** every point averaged with those around it, this many points each way */
  blur?: number;
  /** each point off by up to this much, of 255 */
  noise?: number;
  /** the right edge this much darker than the left */
  shade?: number;
  /** seen in a mirror */
  mirror?: boolean;
  /** room around the code, in points */
  room?: number;
};

// eight numbers that carry four points to four others (the same sum the reader does, done
// apart from it here)
function carry(from: number[][], to: number[][]): number[] {
  const rows: number[][] = [];
  from.forEach(([x = 0, y = 0], i) => {
    const [u = 0, v = 0] = to[i] ?? [];
    rows.push([x, y, 1, 0, 0, 0, -x * u, -y * u, u], [0, 0, 0, x, y, 1, -x * v, -y * v, v]);
  });
  for (let col = 0; col < 8; col++) {
    let pivot = col;
    for (let r = col + 1; r < 8; r++) if (Math.abs(rows[r]?.[col] ?? 0) > Math.abs(rows[pivot]?.[col] ?? 0)) pivot = r;
    const lead = rows[pivot] ?? [];
    rows[pivot] = rows[col] ?? [];
    rows[col] = lead;
    rows.forEach((row, r) => {
      if (r === col) return;
      const by = (row[col] ?? 0) / (lead[col] ?? 1);
      for (let c = col; c < 9; c++) row[c] = (row[c] ?? 0) - by * (lead[c] ?? 0);
    });
  }
  return rows.map((row, i) => (row[8] ?? 0) / (row[i] ?? 1));
}

let seed = 12345;
const chance = (): number => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed / 2147483648; };

/** The code as a picture: white with its quiet edge on a grey table, seen as `view` says. */
function draw(code: Code, view: View): { rgba: Uint8ClampedArray; width: number; height: number } {
  const quiet = 4;
  const span = (code.size + quiet * 2) * view.scale;
  const room = view.room ?? 24;
  const side = Math.ceil(span * 1.45) + room * 2;
  const mid = side / 2;
  const angle = ((view.turn ?? 0) * Math.PI) / 180;
  const tilt = view.tilt ?? [0, 0, 0, 0];
  // the four corners of the white square, in the picture
  const corners = [[-1, -1], [1, -1], [-1, 1], [1, 1]].map(([sx = 0, sy = 0], i) => {
    const reach = (span / 2) * (1 - (tilt[i] ?? 0));
    const x = sx * reach * (view.mirror ? -1 : 1);
    const y = sy * reach;
    return [mid + x * Math.cos(angle) - y * Math.sin(angle), mid + x * Math.sin(angle) + y * Math.cos(angle)];
  });
  const edge = code.size + quiet;
  // from the picture back to the squares
  const back = carry(corners, [[-quiet, -quiet], [edge, -quiet], [-quiet, edge], [edge, edge]]);
  const lum = new Float32Array(side * side);
  for (let y = 0; y < side; y++) {
    for (let x = 0; x < side; x++) {
      let sum = 0;
      for (const oy of [0.25, 0.75]) {
        for (const ox of [0.25, 0.75]) {
          const px = x + ox;
          const py = y + oy;
          const w = (back[6] ?? 0) * px + (back[7] ?? 0) * py + 1;
          const gx = ((back[0] ?? 0) * px + (back[1] ?? 0) * py + (back[2] ?? 0)) / w;
          const gy = ((back[3] ?? 0) * px + (back[4] ?? 0) * py + (back[5] ?? 0)) / w;
          if (gx < -quiet || gy < -quiet || gx >= edge || gy >= edge) sum += 96;
          else if (gx < 0 || gy < 0 || gx >= code.size || gy >= code.size) sum += 235;
          else sum += code.squares[Math.floor(gy) * code.size + Math.floor(gx)] ? 28 : 235;
        }
      }
      lum[y * side + x] = sum / 4;
    }
  }
  const blur = view.blur ?? 0;
  const soft = new Float32Array(lum);
  if (blur) {
    for (let y = 0; y < side; y++) {
      for (let x = 0; x < side; x++) {
        let sum = 0;
        let n = 0;
        for (let dy = -blur; dy <= blur; dy++) {
          for (let dx = -blur; dx <= blur; dx++) {
            const at = lum[(y + dy) * side + x + dx];
            if (x + dx < 0 || x + dx >= side || at === undefined) continue;
            sum += at;
            n++;
          }
        }
        soft[y * side + x] = sum / n;
      }
    }
  }
  const rgba = new Uint8ClampedArray(side * side * 4);
  for (let i = 0; i < side * side; i++) {
    const x = i % side;
    const v = (soft[i] ?? 0) * (1 - ((view.shade ?? 0) * x) / side) + (chance() * 2 - 1) * (view.noise ?? 0);
    rgba[i * 4] = v;
    rgba[i * 4 + 1] = v;
    rgba[i * 4 + 2] = v;
    rgba[i * 4 + 3] = 255;
  }
  return { rgba, width: side, height: side };
}

const said: string[] = [];
function check(name: string, got: string | null, want: string | null): void {
  said.push(`${got === want ? 'KEPT' : 'LOST'}  ${name}${got === want ? '' : `  read ${JSON.stringify(got)}, wanted ${JSON.stringify(want)}`}`);
}

const all = codes();
// every code, plainly and turned; the pairing addresses and the small codes also as a
// hand-held camera sees them
const plain: Array<[string, View]> = [
  ['straight, 4 points a square', { scale: 4 }],
  ['straight, 2.6 points a square', { scale: 2.6 }],
  ['a quarter turn', { scale: 3, turn: 90 }],
  ['upside down', { scale: 3, turn: 180 }],
  ['three quarter turns', { scale: 3, turn: 270 }],
];
const hand: Array<[string, View]> = [
  ['turned 23 degrees', { scale: 5, turn: 23 }],
  ['turned 45 degrees', { scale: 5, turn: 45 }],
  ['seen from the side', { scale: 6, tilt: [0, 0.18, 0, 0.1] }],
  ['seen from below, turned', { scale: 6, turn: -12, tilt: [0.14, 0.14, 0, 0] }],
  ['out of focus', { scale: 6, blur: 1 }],
  ['out of focus, noisy, darker to the right, turned', { scale: 7, blur: 1, noise: 14, shade: 0.45, turn: 8 }],
  ['in a mirror', { scale: 4, mirror: true }],
  ['small in a wide picture', { scale: 3, room: 220, turn: 5 }],
];
for (const code of all) {
  const name = `${String(code.size)} squares, "${code.text.length > 40 ? code.text.slice(0, 37) + '…' : code.text}"`;
  for (const [how, view] of plain) {
    const p = draw(code, view);
    check(`${name}: ${how}`, read(p.rgba, p.width, p.height), code.text);
  }
  if (code.size > 61) continue;
  for (const [how, view] of hand) {
    // the smallest code (21 squares, up to 17 letters: never a pairing address) has no
    // fourth mark to tell a tilt by, and is read only when seen straight on
    if (code.size === 21 && view.tilt) continue;
    const p = draw(code, view);
    check(`${name}: ${how}`, read(p.rgba, p.width, p.height), code.text);
  }
}

// squares misread: the code's own correction mends them
const first = all[0];
if (!first) throw new Error('no codes');
{
  const hurt = { ...first, squares: new Uint8Array(first.squares) };
  // a blot over part of the data, well inside what level M mends
  for (let r = 14; r < 19; r++) for (let c = 14; c < 20; c++) hurt.squares[r * hurt.size + c] = 1;
  const p = draw(hurt, { scale: 4 });
  check('a pairing address with a blot on it', read(p.rgba, p.width, p.height), first.text);
  const ruined = { ...first, squares: new Uint8Array(first.squares) };
  for (let r = 9; r < first.size - 9; r++) for (let c = 9; c < first.size - 2; c++) ruined.squares[r * ruined.size + c] = (r * 7 + c * 3) % 2;
  const q = draw(ruined, { scale: 4 });
  check('a code whose data is ruined reads as nothing, not as something else', read(q.rgba, q.width, q.height), null);
}
// pictures with no code in them
{
  const side = 240;
  const blank = new Uint8ClampedArray(side * side * 4).fill(255);
  check('a white picture', read(blank, side, side), null);
  const noise = new Uint8ClampedArray(side * side * 4);
  for (let i = 0; i < noise.length; i++) noise[i] = i % 4 === 3 ? 255 : Math.floor(chance() * 256);
  check('a picture of noise', read(noise, side, side), null);
  const stripes = new Uint8ClampedArray(side * side * 4);
  for (let i = 0; i < side * side; i++) stripes.fill(Math.floor((i % side) / 6) % 2 ? 20 : 230, i * 4, i * 4 + 3);
  check('a picture of stripes', read(stripes, side, side), null);
  check('a picture too small to hold a code', read(new Uint8ClampedArray(20 * 20 * 4), 20, 20), null);
  check('fewer bytes than the size says', read(new Uint8ClampedArray(100), 100, 100), null);
}

const lost = said.filter((line) => !line.startsWith('KEPT'));
if (process.argv.includes('--all') || lost.length) console.log((process.argv.includes('--all') ? said : lost).join('\n'));
console.log(`scan: ${String(said.length - lost.length)} of ${String(said.length)} codes read`);
process.exit(lost.length ? 1 : 0);
