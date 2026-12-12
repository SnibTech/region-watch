// Reads a QR code out of a picture: the camera's, on the page that pairs a browser, where
// the browser has no reader of its own (BarcodeDetector). Written for this page and loaded
// by it only when the camera is used; it takes a picture's bytes and gives the text, and
// touches nothing else: no page, no network, nothing kept.
//
// The way through: light and dark by what is around each point; the three corner marks by
// their 1:1:3:1:1 stripes; the fourth corner by the small mark near it; the grid read
// through the tilt that those four points give; then the code's own rules (format, mask,
// blocks, Reed-Solomon, the text). Kanji and codes split over several pictures are not
// read. The numbers in the two tables are those of the standard (ISO/IEC 18004).

// For each version (a line) and each level L, M, Q, H: the correcting bytes of a block,
// then the data bytes and the count of the first kind of block, then of the second kind.
const QR_BLOCKS: number[][] = `7 19 1 0 0 10 16 1 0 0 13 13 1 0 0 17 9 1 0 0
10 34 1 0 0 16 28 1 0 0 22 22 1 0 0 28 16 1 0 0
15 55 1 0 0 26 44 1 0 0 18 17 2 0 0 22 13 2 0 0
20 80 1 0 0 18 32 2 0 0 26 24 2 0 0 16 9 4 0 0
26 108 1 0 0 24 43 2 0 0 18 15 2 16 2 22 11 2 12 2
18 68 2 0 0 16 27 4 0 0 24 19 4 0 0 28 15 4 0 0
20 78 2 0 0 18 31 4 0 0 18 14 2 15 4 26 13 4 14 1
24 97 2 0 0 22 38 2 39 2 22 18 4 19 2 26 14 4 15 2
30 116 2 0 0 22 36 3 37 2 20 16 4 17 4 24 12 4 13 4
18 68 2 69 2 26 43 4 44 1 24 19 6 20 2 28 15 6 16 2
20 81 4 0 0 30 50 1 51 4 28 22 4 23 4 24 12 3 13 8
24 92 2 93 2 22 36 6 37 2 26 20 4 21 6 28 14 7 15 4
26 107 4 0 0 22 37 8 38 1 24 20 8 21 4 22 11 12 12 4
30 115 3 116 1 24 40 4 41 5 20 16 11 17 5 24 12 11 13 5
22 87 5 88 1 24 41 5 42 5 30 24 5 25 7 24 12 11 13 7
24 98 5 99 1 28 45 7 46 3 24 19 15 20 2 30 15 3 16 13
28 107 1 108 5 28 46 10 47 1 28 22 1 23 15 28 14 2 15 17
30 120 5 121 1 26 43 9 44 4 28 22 17 23 1 28 14 2 15 19
28 113 3 114 4 26 44 3 45 11 26 21 17 22 4 26 13 9 14 16
28 107 3 108 5 26 41 3 42 13 30 24 15 25 5 28 15 15 16 10
28 116 4 117 4 26 42 17 0 0 28 22 17 23 6 30 16 19 17 6
28 111 2 112 7 28 46 17 0 0 30 24 7 25 16 24 13 34 0 0
30 121 4 122 5 28 47 4 48 14 30 24 11 25 14 30 15 16 16 14
30 117 6 118 4 28 45 6 46 14 30 24 11 25 16 30 16 30 17 2
26 106 8 107 4 28 47 8 48 13 30 24 7 25 22 30 15 22 16 13
28 114 10 115 2 28 46 19 47 4 28 22 28 23 6 30 16 33 17 4
30 122 8 123 4 28 45 22 46 3 30 23 8 24 26 30 15 12 16 28
30 117 3 118 10 28 45 3 46 23 30 24 4 25 31 30 15 11 16 31
30 116 7 117 7 28 45 21 46 7 30 23 1 24 37 30 15 19 16 26
30 115 5 116 10 28 47 19 48 10 30 24 15 25 25 30 15 23 16 25
30 115 13 116 3 28 46 2 47 29 30 24 42 25 1 30 15 23 16 28
30 115 17 0 0 28 46 10 47 23 30 24 10 25 35 30 15 19 16 35
30 115 17 116 1 28 46 14 47 21 30 24 29 25 19 30 15 11 16 46
30 115 13 116 6 28 46 14 47 23 30 24 44 25 7 30 16 59 17 1
30 121 12 122 7 28 47 12 48 26 30 24 39 25 14 30 15 22 16 41
30 121 6 122 14 28 47 6 48 34 30 24 46 25 10 30 15 2 16 64
30 122 17 123 4 28 46 29 47 14 30 24 49 25 10 30 15 24 16 46
30 122 4 123 18 28 46 13 47 32 30 24 48 25 14 30 15 42 16 32
30 117 20 118 4 28 47 40 48 7 30 24 43 25 22 30 15 10 16 67
30 118 19 119 6 28 47 18 48 31 30 24 34 25 34 30 15 20 16 61`.split('\n').map((line) => line.split(' ').map(Number));
// Where the small marks sit, from version 7 on (a line each); below that it is 6 and the
// seventh from the far edge.
const QR_MARKS: number[][] = `6 22 38
6 24 42
6 26 46
6 28 50
6 30 54
6 32 58
6 34 62
6 26 46 66
6 26 48 70
6 26 50 74
6 30 54 78
6 30 56 82
6 30 58 86
6 34 62 90
6 28 50 72 94
6 26 50 74 98
6 30 54 78 102
6 28 54 80 106
6 32 58 84 110
6 30 58 86 114
6 34 62 90 118
6 26 50 74 98 122
6 30 54 78 102 126
6 26 52 78 104 130
6 30 56 82 108 134
6 34 60 86 112 138
6 30 58 86 114 142
6 34 62 90 118 146
6 30 54 78 102 126 150
6 24 50 76 102 128 154
6 28 54 80 106 132 158
6 32 58 84 110 136 162
6 26 54 82 110 138 166
6 30 58 86 114 142 170`.split('\n').map((line) => line.split(' ').map(Number));

const qrAt = (list: ArrayLike<number>, i: number): number => list[i] ?? 0;

// ---- the arithmetic of the correcting code: bytes as a field of 256 numbers
const QR_EXP = new Uint8Array(512);
const QR_LOG = new Uint8Array(256);
(() => {
  let x = 1;
  for (let i = 0; i < 255; i++) {
    QR_EXP[i] = x;
    QR_LOG[x] = i;
    x <<= 1;
    if (x & 0x100) x ^= 0x11d;
  }
  for (let i = 255; i < 512; i++) QR_EXP[i] = qrAt(QR_EXP, i - 255);
})();
const qrMul = (a: number, b: number): number => (a === 0 || b === 0 ? 0 : qrAt(QR_EXP, qrAt(QR_LOG, a) + qrAt(QR_LOG, b)));
const qrDiv = (a: number, b: number): number => (a === 0 ? 0 : qrAt(QR_EXP, qrAt(QR_LOG, a) + 255 - qrAt(QR_LOG, b)));
// a polynomial (lowest power first) at a point
function qrValue(poly: ArrayLike<number>, x: number): number {
  let y = 0;
  for (let i = poly.length - 1; i >= 0; i--) y = qrMul(y, x) ^ qrAt(poly, i);
  return y;
}
function qrSyndromes(block: Uint8Array, extra: number): Uint8Array {
  const out = new Uint8Array(extra);
  for (let i = 0; i < extra; i++) {
    let s = 0;
    for (const byte of block) s = qrMul(s, qrAt(QR_EXP, i)) ^ byte;
    out[i] = s;
  }
  return out;
}

/// Puts right what was misread in one block (its last `extra` bytes are the correcting
/// ones). False when more is wrong than they can mend.
function qrMend(block: Uint8Array, extra: number): boolean {
  const synd = qrSyndromes(block, extra);
  if (synd.every((s) => s === 0)) return true;
  // which places are wrong: the polynomial whose roots name them (Berlekamp-Massey)
  let sigma = [1];
  let before = [1];
  let length = 0;
  let gap = 1;
  let last = 1;
  for (let r = 0; r < extra; r++) {
    let d = qrAt(synd, r);
    for (let i = 1; i <= length; i++) d ^= qrMul(qrAt(sigma, i), qrAt(synd, r - i));
    if (d === 0) { gap++; continue; }
    const scale = qrDiv(d, last);
    const next = sigma.slice();
    for (let i = 0; i < before.length; i++) next[i + gap] = qrAt(next, i + gap) ^ qrMul(scale, qrAt(before, i));
    for (let i = 0; i < next.length; i++) next[i] = qrAt(next, i);
    if (2 * length <= r) {
      before = sigma;
      length = r + 1 - length;
      last = d;
      gap = 1;
    } else {
      gap++;
    }
    sigma = next;
  }
  if (length * 2 > extra) return false;
  const n = block.length;
  const places: number[] = [];
  for (let p = 0; p < n; p++) if (qrValue(sigma, qrAt(QR_EXP, (255 - (p % 255)) % 255)) === 0) places.push(p);
  if (places.length !== length) return false;
  // by how much each is wrong (Forney)
  const omega = new Uint8Array(extra);
  for (let i = 0; i < extra; i++) {
    let v = 0;
    for (let j = 0; j <= i && j < sigma.length; j++) v ^= qrMul(qrAt(sigma, j), qrAt(synd, i - j));
    omega[i] = v;
  }
  for (const p of places) {
    const x = qrAt(QR_EXP, p % 255);
    const back = qrAt(QR_EXP, (255 - (p % 255)) % 255);
    let slope = 0;
    let power = 1;
    for (let i = 1; i < sigma.length; i += 2) {
      slope ^= qrMul(qrAt(sigma, i), power);
      power = qrMul(power, qrMul(back, back));
    }
    if (slope === 0) return false;
    const at = n - 1 - p;
    block[at] = qrAt(block, at) ^ qrMul(x, qrDiv(qrValue(omega, back), slope));
  }
  return qrSyndromes(block, extra).every((s) => s === 0);
}

// ---- the grid of a code, once its squares are known
const qrMarksOf = (version: number): number[] => (version === 1 ? [] : version < 7 ? [6, 4 * version + 10] : QR_MARKS[version - 7] ?? []);

/// The squares that hold no data: the marks, the timing stripes, the format and version.
function qrFixed(version: number): Uint8Array {
  const size = 17 + 4 * version;
  const fixed = new Uint8Array(size * size);
  const fill = (row: number, col: number, rows: number, cols: number): void => {
    for (let r = row; r < row + rows; r++) for (let c = col; c < col + cols; c++) fixed[r * size + c] = 1;
  };
  fill(0, 0, 9, 9);
  fill(0, size - 8, 9, 8);
  fill(size - 8, 0, 8, 9);
  fill(6, 0, 1, size);
  fill(0, 6, size, 1);
  const marks = qrMarksOf(version);
  const end = marks.length - 1;
  marks.forEach((row, i) => {
    marks.forEach((col, j) => {
      if ((i === 0 && j === 0) || (i === 0 && j === end) || (i === end && j === 0)) return;
      fill(row - 2, col - 2, 5, 5);
    });
  });
  if (version >= 7) {
    fill(0, size - 11, 6, 3);
    fill(size - 11, 0, 3, 6);
  }
  return fixed;
}

const QR_MASKS: Array<(r: number, c: number) => boolean> = [
  (r, c) => (r + c) % 2 === 0,
  (r) => r % 2 === 0,
  (_r, c) => c % 3 === 0,
  (r, c) => (r + c) % 3 === 0,
  (r, c) => (Math.floor(r / 2) + Math.floor(c / 3)) % 2 === 0,
  (r, c) => ((r * c) % 2) + ((r * c) % 3) === 0,
  (r, c) => (((r * c) % 2) + ((r * c) % 3)) % 2 === 0,
  (r, c) => (((r + c) % 2) + ((r * c) % 3)) % 2 === 0,
];

/// The level (0 L, 1 M, 2 Q, 3 H) and the mask, from the 15 format squares; they are there
/// twice, and up to three of them may be misread.
function qrFormat(grid: Uint8Array, size: number): { level: number; mask: number } | null {
  const bit = (row: number, col: number): number => qrAt(grid, row * size + col);
  let first = 0;
  let second = 0;
  for (const [col, row] of [[0, 8], [1, 8], [2, 8], [3, 8], [4, 8], [5, 8], [7, 8], [8, 8], [8, 7], [8, 5], [8, 4], [8, 3], [8, 2], [8, 1], [8, 0]]) first = (first << 1) | bit(row ?? 0, col ?? 0);
  for (let row = size - 1; row >= size - 7; row--) second = (second << 1) | bit(row, 8);
  for (let col = size - 8; col < size; col++) second = (second << 1) | bit(8, col);
  let best: { level: number; mask: number } | null = null;
  let least = 4;
  for (let data = 0; data < 32; data++) {
    let rest = data << 10;
    for (let i = 14; i >= 10; i--) if (rest & (1 << i)) rest ^= 0x537 << (i - 10);
    const word = ((data << 10) | rest) ^ 0x5412;
    for (const read of [first, second]) {
      let off = 0;
      for (let d = word ^ read; d; d &= d - 1) off++;
      if (off < least) {
        least = off;
        best = { level: (data >> 3) ^ 1, mask: data & 7 };
      }
    }
  }
  return best;
}

/// The text in a grid of squares (1 dark), or null when it is no code that can be read.
function qrText(grid: Uint8Array, version: number): string | null {
  const size = 17 + 4 * version;
  const format = qrFormat(grid, size);
  const spec = QR_BLOCKS[version - 1];
  const mask = format ? QR_MASKS[format.mask] : undefined;
  if (!format || !spec || !mask) return null;
  const extra = qrAt(spec, format.level * 5);
  const sizes: number[] = [];
  for (const kind of [1, 3]) for (let i = 0; i < qrAt(spec, format.level * 5 + kind + 1); i++) sizes.push(qrAt(spec, format.level * 5 + kind));
  const total = sizes.reduce((sum, s) => sum + s + extra, 0);
  // the bytes, in the order they wind through the grid: two columns at a time from the
  // right, up and then down, the timing column left out
  const fixed = qrFixed(version);
  const bytes = new Uint8Array(total);
  let count = 0;
  let up = true;
  for (let right = size - 1; right > 0; right -= 2) {
    if (right === 6) right--;
    for (let step = 0; step < size; step++) {
      const row = up ? size - 1 - step : step;
      for (const col of [right, right - 1]) {
        const at = row * size + col;
        if (qrAt(fixed, at) || count >= total * 8) continue;
        const dark = qrAt(grid, at) !== 0;
        if (dark !== mask(row, col)) bytes[count >> 3] = qrAt(bytes, count >> 3) | (0x80 >> (count & 7));
        count++;
      }
    }
    up = !up;
  }
  if (count < total * 8) return null;
  // the blocks are dealt out byte by byte; each is put together and mended on its own
  const blocks = sizes.map((s) => new Uint8Array(s + extra));
  let from = 0;
  const most = Math.max(...sizes);
  for (let i = 0; i < most; i++) for (const [b, block] of blocks.entries()) if (i < qrAt(sizes, b)) block[i] = qrAt(bytes, from++);
  for (let i = 0; i < extra; i++) for (const [b, block] of blocks.entries()) block[qrAt(sizes, b) + i] = qrAt(bytes, from++);
  const data: number[] = [];
  for (const [b, block] of blocks.entries()) {
    if (!qrMend(block, extra)) return null;
    data.push(...block.subarray(0, qrAt(sizes, b)));
  }
  return qrWords(data, version);
}

/// The text the data bytes spell: numbers, capitals or bytes, each part with its length.
function qrWords(data: number[], version: number): string | null {
  let at = 0;
  const take = (bits: number): number => {
    let v = 0;
    for (let i = 0; i < bits; i++, at++) v = (v << 1) | ((qrAt(data, at >> 3) >> (7 - (at & 7))) & 1);
    return v;
  };
  const left = (): number => data.length * 8 - at;
  const wide = version < 10 ? 0 : version < 27 ? 1 : 2;
  const CAPITALS = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:';
  let text = '';
  const bytes: number[] = [];
  // bytes are kept until something else comes, so that a letter split over two parts holds
  const flush = (): boolean => {
    if (!bytes.length) return true;
    try {
      text += new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array(bytes));
    } catch {
      text += String.fromCharCode(...bytes);
    }
    bytes.length = 0;
    return true;
  };
  while (left() >= 4) {
    const mode = take(4);
    if (mode === 0) break;
    if (mode === 7) {
      // which letters the bytes mean: said, and taken as UTF-8 or Latin-1 either way
      const lead = take(8);
      if (lead & 0x80) take(lead & 0x40 ? 16 : 8);
      continue;
    }
    if (mode === 4) {
      const n = take(qrAt([8, 16, 16], wide));
      if (left() < n * 8) return null;
      for (let i = 0; i < n; i++) bytes.push(take(8));
      continue;
    }
    flush();
    if (mode === 1) {
      let n = take(qrAt([10, 12, 14], wide));
      for (; n >= 3; n -= 3) text += String(take(10)).padStart(3, '0');
      if (n === 2) text += String(take(7)).padStart(2, '0');
      if (n === 1) text += String(take(4));
    } else if (mode === 2) {
      let n = take(qrAt([9, 11, 13], wide));
      for (; n >= 2; n -= 2) {
        const pair = take(11);
        text += CAPITALS.charAt(Math.floor(pair / 45)) + CAPITALS.charAt(pair % 45);
      }
      if (n === 1) text += CAPITALS.charAt(take(6));
    } else {
      return null;
    }
    if (left() < 0) return null;
  }
  flush();
  return text;
}

// ---- finding the code in a picture
type QrSpot = { x: number; y: number; size: number; hits: number; off: number };

/// Light and dark: a point is dark when it is clearly darker than what is around it, so a
/// screen in a dim room and one in the sun read alike.
function qrDark(rgba: ArrayLike<number>, width: number, height: number): Uint8Array {
  const lum = new Uint8Array(width * height);
  for (let i = 0, at = 0; i < lum.length; i++, at += 4) lum[i] = ((rgba[at] ?? 0) * 77 + (rgba[at + 1] ?? 0) * 150 + (rgba[at + 2] ?? 0) * 29) >> 8;
  // the sum of all points above and to the left of each, so that the sum over any
  // rectangle is four look-ups
  const line = width + 1;
  const sums = new Uint32Array(line * (height + 1));
  for (let y = 0; y < height; y++) {
    let row = 0;
    for (let x = 0; x < width; x++) {
      row += lum[y * width + x] ?? 0;
      sums[(y + 1) * line + x + 1] = (sums[y * line + x + 1] ?? 0) + row;
    }
  }
  const half = Math.max(8, Math.floor(Math.min(width, height) / 16));
  const dark = new Uint8Array(width * height);
  for (let y = 0; y < height; y++) {
    const top = Math.max(0, y - half) * line;
    const bottom = Math.min(height, y + half + 1) * line;
    const rows = (bottom - top) / line;
    for (let x = 0; x < width; x++) {
      const leftEdge = Math.max(0, x - half);
      const rightEdge = Math.min(width, x + half + 1);
      const sum = (sums[bottom + rightEdge] ?? 0) - (sums[top + rightEdge] ?? 0) - (sums[bottom + leftEdge] ?? 0) + (sums[top + leftEdge] ?? 0);
      if ((lum[y * width + x] ?? 0) * rows * (rightEdge - leftEdge) < sum * QR_SHADE) dark[y * width + x] = 1;
    }
  }
  return dark;
}

const QR_SHADE = 0.92;
type QrPicture = { dark: Uint8Array; width: number; height: number };
const qrIs = (p: QrPicture, x: number, y: number): boolean => x >= 0 && y >= 0 && x < p.width && y < p.height && p.dark[y * p.width + x] === 1;

const QR_BACK: Array<[number, boolean]> = [[2, true], [1, false], [0, true]];
const QR_ON: Array<[number, boolean]> = [[2, true], [3, false], [4, true]];
/// From a dark point, the five stripes through it along a line (dark, light, dark, light,
/// dark, the point in the middle one): their lengths, and where the middle one's centre is.
function qrStripes(p: QrPicture, x: number, y: number, dx: number, dy: number): { runs: number[]; centre: number } | null {
  const runs = [0, 0, 0, 0, 0];
  const limit = Math.max(p.width, p.height);
  const inside = (steps: number): boolean => x + dx * steps >= 0 && y + dy * steps >= 0 && x + dx * steps <= p.width - 1 && y + dy * steps <= p.height - 1;
  let back = 0;
  for (const [index, want] of QR_BACK) {
    while (back < limit && inside(-(back + 1)) && qrIs(p, Math.round(x - dx * (back + 1)), Math.round(y - dy * (back + 1))) === want) {
      back++;
      runs[index] = qrAt(runs, index) + 1;
    }
  }
  const before = qrAt(runs, 2);
  let on = 0;
  for (const [index, want] of QR_ON) {
    while (on < limit && inside(on) && qrIs(p, Math.round(x + dx * on), Math.round(y + dy * on)) === want) {
      on++;
      runs[index] = qrAt(runs, index) + 1;
    }
  }
  if (runs.some((r) => r === 0)) return null;
  return { runs, centre: (qrAt(runs, 2) - 1) / 2 - before };
}
/// Are five stripes those of a corner mark: 1, 1, 3, 1, 1?
function qrCorner(runs: number[], loose = 0.7): boolean {
  const unit = runs.reduce((a, b) => a + b, 0) / 7;
  const slack = unit * loose;
  return unit >= 1 && runs.every((r, i) => Math.abs(r - (i === 2 ? 3 : 1) * unit) < (i === 2 ? 3 : 1) * slack);
}

/// The corner marks in the picture: every place where the stripes are right both across
/// and down, places close together counted as one.
function qrCorners(p: QrPicture): QrSpot[] {
  const spots: QrSpot[] = [];
  // where the shade changes along a line, kept for the line in hand
  const edges = new Int32Array(p.width + 2);
  const { dark, width } = p;
  for (let y = 0; y < p.height; y += 2) {
    let count = 0;
    let was = 0;
    const start = y * width;
    for (let x = 0; x < width; x++) {
      const now = dark[start + x];
      if (now !== was) { edges[count++] = x; was = now ?? 0; }
    }
    if (was) edges[count++] = width;
    // edges come in pairs: where a dark stripe begins, and where it ends
    for (let k = 2; k + 3 < count; k += 2) {
      const x = edges[k] ?? 0;
      const end = edges[k + 1] ?? 0;
      // a quick look first: is the stripe about three times its neighbours, on both sides?
      const unit = ((edges[k + 3] ?? 0) - (edges[k - 2] ?? 0)) / 7;
      const slack = unit * 0.7;
      if (Math.abs(end - x - 3 * unit) >= 3 * slack || Math.abs(x - (edges[k - 1] ?? 0) - unit) >= slack || Math.abs((edges[k + 2] ?? 0) - end - unit) >= slack) continue;
      const mid = Math.floor((x + end - 1) / 2);
      const across = qrStripes(p, mid, y, 1, 0);
      if (across && qrCorner(across.runs) && Math.abs(across.centre) <= 1) {
        const down = qrStripes(p, mid, y, 0, 1);
        if (down && qrCorner(down.runs)) {
          const cy = Math.round(y + down.centre);
          const again = qrStripes(p, mid, cy, 1, 0);
          // a line through the middle of a corner mark crosses the same stripes whichever
          // way it runs: the slanted one sorts out what only looks like a mark
          const slanted = again ? qrStripes(p, Math.round(mid + again.centre), cy, 1, 1) : null;
          if (again && qrCorner(again.runs) && slanted && qrCorner(slanted.runs, 1)) {
            const cx = mid + again.centre;
            const size = (again.runs.reduce((a, b) => a + b, 0) + down.runs.reduce((a, b) => a + b, 0)) / 14;
            // how far its stripes are from 1, 1, 3, 1, 1: the true marks are the nearest
            const off = [again.runs, down.runs, slanted.runs].reduce((sum, runs) => {
              const unit = runs.reduce((a, b) => a + b, 0) / 7;
              return sum + runs.reduce((a, r, i) => a + Math.abs(r / unit - (i === 2 ? 3 : 1)), 0);
            }, 0);
            const known = spots.find((s) => Math.abs(s.x - cx) <= s.size * 2 && Math.abs(s.y - cy) <= s.size * 2);
            if (known) {
              known.x = (known.x * known.hits + cx) / (known.hits + 1);
              known.y = (known.y * known.hits + cy) / (known.hits + 1);
              known.size = (known.size * known.hits + size) / (known.hits + 1);
              known.off = (known.off * known.hits + off) / (known.hits + 1);
              known.hits++;
            } else {
              spots.push({ x: cx, y: cy, size, hits: 1, off });
            }
          }
        }
      }
    }
  }
  return spots;
}

type QrPoint = { x: number; y: number };
const qrFar = (a: QrPoint, b: QrPoint): number => Math.hypot(a.x - b.x, a.y - b.y);

/// How many squares the code has along a side, counted on the stripe of single squares
/// that runs from one corner mark to the next (dark, light, dark…), three squares to the
/// inside of the line between their centres. 0 when it cannot be counted.
function qrCount(p: QrPicture, from: QrPoint, to: QrPoint, inward: QrPoint, unit: number): number {
  const far = qrFar(inward, from);
  const ox = ((inward.x - from.x) / far) * unit * 3;
  const oy = ((inward.y - from.y) / far) * unit * 3;
  const length = qrFar(from, to);
  const dx = (to.x - from.x) / length;
  const dy = (to.y - from.y) / length;
  let changes = 0;
  let was = true;
  let run = 0;
  for (let step = 0; step <= length; step += 0.5) {
    const now = qrIs(p, Math.round(from.x + ox + dx * step), Math.round(from.y + oy + dy * step));
    if (now === was) { run++; continue; }
    // a single point of the other shade is a speck, not a square
    if (run < 1 && changes > 0 && unit >= 3) { changes--; was = now; continue; }
    changes++;
    was = now;
    run = 0;
  }
  return was ? changes + 13 : 0;
}

/// The small mark near the fourth corner: a dark square in a light ring in a dark ring,
/// looked for around where it should be.
function qrSmallMark(p: QrPicture, near: QrPoint, unit: number): QrPoint | null {
  let best: QrPoint | null = null;
  let least = Infinity;
  const reach = Math.ceil(unit * 6);
  const fits = (runs: number[]): boolean => [1, 2, 3].every((i) => Math.abs(qrAt(runs, i) - unit) < unit * 0.75) && qrAt(runs, 0) >= unit * 0.4 && qrAt(runs, 4) >= unit * 0.4;
  for (let y = Math.round(near.y) - reach; y <= Math.round(near.y) + reach; y++) {
    for (let x = Math.round(near.x) - reach; x <= Math.round(near.x) + reach; x++) {
      if (!qrIs(p, x, y) || qrIs(p, x - 1, y)) continue;
      const across = qrStripes(p, x, y, 1, 0);
      if (!across || !fits(across.runs)) continue;
      const cx = Math.round(x + across.centre);
      const down = qrStripes(p, cx, y, 0, 1);
      if (!down || !fits(down.runs)) continue;
      const found = { x: x + across.centre, y: y + down.centre };
      const off = qrFar(found, near);
      if (off < least) {
        least = off;
        best = found;
      }
    }
  }
  return best;
}

/// The tilt that carries four points of the grid to four points of the picture, as the
/// eight numbers of a projective map; null when the points do not span one.
function qrTilt(grid: QrPoint[], picture: QrPoint[]): number[] | null {
  const rows: number[][] = [];
  grid.forEach((g, i) => {
    const q = picture[i] ?? { x: 0, y: 0 };
    rows.push([g.x, g.y, 1, 0, 0, 0, -g.x * q.x, -g.y * q.x, q.x]);
    rows.push([0, 0, 0, g.x, g.y, 1, -g.x * q.y, -g.y * q.y, q.y]);
  });
  for (let col = 0; col < 8; col++) {
    let pivot = col;
    for (let r = col + 1; r < 8; r++) if (Math.abs(qrAt(rows[r] ?? [], col)) > Math.abs(qrAt(rows[pivot] ?? [], col))) pivot = r;
    const lead = rows[pivot];
    const here = rows[col];
    if (!lead || !here || Math.abs(qrAt(lead, col)) < 1e-9) return null;
    rows[pivot] = here;
    rows[col] = lead;
    for (let r = 0; r < 8; r++) {
      const row = rows[r];
      if (r === col || !row) continue;
      const by = qrAt(row, col) / qrAt(lead, col);
      for (let c = col; c < 9; c++) row[c] = qrAt(row, c) - by * qrAt(lead, c);
    }
  }
  return rows.map((row, i) => qrAt(row, 8) / qrAt(row, i));
}

/// Reads the code whose three corner marks are these (the first at the corner between
/// the other two), trying the sizes near the one the distances speak for.
function qrFrom(p: QrPicture, a: QrSpot, b: QrSpot, c: QrSpot): string | null {
  // how wide a square is in the picture, along the code's own sides: a seventh of a
  // corner mark, measured towards the next one
  const widths: number[] = [];
  for (const [from, to] of [[a, b], [b, a], [a, c], [c, a]]) {
    if (!from || !to) continue;
    const far = qrFar(from, to);
    const seen = qrStripes(p, Math.round(from.x), Math.round(from.y), (to.x - from.x) / far, (to.y - from.y) / far);
    if (seen) widths.push(seen.runs.reduce((sum, r) => sum + r, 0) / 7);
  }
  if (!widths.length) return null;
  const unit = widths.reduce((sum, w) => sum + w, 0) / widths.length;
  const guess = Math.round(((qrFar(a, b) + qrFar(a, c)) / (2 * unit) + 7 - 17) / 4);
  const versions: number[] = [];
  for (const counted of [qrCount(p, a, b, c, unit), qrCount(p, a, c, b, unit)]) if (counted) versions.push(Math.round((counted - 17) / 4));
  versions.push(guess, guess - 1, guess + 1);
  for (const [n, version] of versions.entries()) {
    if (version < 1 || version > 40 || versions.indexOf(version) !== n) continue;
    const size = 17 + 4 * version;
    const corner = { x: b.x + c.x - a.x, y: b.y + c.y - a.y };
    let fourth = { grid: { x: size - 3.5, y: size - 3.5 }, picture: corner };
    if (version >= 2) {
      const share = 1 - 3 / (size - 7);
      const mark = qrSmallMark(p, { x: a.x + (corner.x - a.x) * share, y: a.y + (corner.y - a.y) * share }, unit);
      if (mark) fourth = { grid: { x: size - 6.5, y: size - 6.5 }, picture: mark };
    }
    const tilt = qrTilt([{ x: 3.5, y: 3.5 }, { x: size - 3.5, y: 3.5 }, { x: 3.5, y: size - 3.5 }, fourth.grid], [a, b, c, fourth.picture]);
    if (!tilt) continue;
    const grid = new Uint8Array(size * size);
    for (let row = 0; row < size; row++) {
      for (let col = 0; col < size; col++) {
        const gx = col + 0.5;
        const gy = row + 0.5;
        const w = qrAt(tilt, 6) * gx + qrAt(tilt, 7) * gy + 1;
        const x = Math.floor((qrAt(tilt, 0) * gx + qrAt(tilt, 1) * gy + qrAt(tilt, 2)) / w);
        const y = Math.floor((qrAt(tilt, 3) * gx + qrAt(tilt, 4) * gy + qrAt(tilt, 5)) / w);
        if (qrIs(p, x, y)) grid[row * size + col] = 1;
      }
    }
    const text = qrText(grid, version);
    if (text !== null) return text;
  }
  return null;
}

/// The text of the QR code in a picture (its bytes as red, green, blue, opacity), or null
/// when none can be read in it.
function readQr(rgba: ArrayLike<number>, width: number, height: number): string | null {
  if (width < 21 || height < 21 || rgba.length < width * height * 4) return null;
  const p = { dark: qrDark(rgba, width, height), width, height };
  const all = qrCorners(p);
  const sure = all.filter((s) => s.hits >= 2);
  const spots = (sure.length >= 3 ? sure : all).sort((m, n) => m.off - n.off).slice(0, 24);
  // every three of them that could be a code's corners, the likeliest first
  const threes: Array<{ a: QrSpot; b: QrSpot; c: QrSpot; off: number }> = [];
  for (let i = 0; i < spots.length; i++) {
    for (let j = i + 1; j < spots.length; j++) {
      for (let k = j + 1; k < spots.length; k++) {
        const three = [spots[i], spots[j], spots[k]].filter((s) => s !== undefined);
        // the corner between the two others is the one across from the longest side
        const [a, b, c] = three.map((s, n) => ({ s, across: qrFar(three[(n + 1) % 3] ?? s, three[(n + 2) % 3] ?? s) })).sort((m, n) => n.across - m.across).map((m) => m.s);
        if (!a || !b || !c) continue;
        const ab = qrFar(a, b);
        const ac = qrFar(a, c);
        const square = Math.abs(((b.x - a.x) * (c.x - a.x) + (b.y - a.y) * (c.y - a.y)) / (ab * ac));
        const sizes = three.map((s) => s.size);
        // corner marks of one code are alike in size, and at least 14 squares apart
        if (Math.max(...sizes) > Math.min(...sizes) * 1.6 || Math.min(ab, ac) < Math.min(...sizes) * 10) continue;
        const off = Math.abs(ab - ac) / Math.max(ab, ac) + square + (Math.max(...sizes) - Math.min(...sizes)) / Math.max(...sizes);
        // b to the right of a, c below it: turning from one to the other goes clockwise
        const clockwise = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) > 0;
        threes.push(clockwise ? { a, b, c, off } : { a, b: c, c: b, off });
      }
    }
  }
  threes.sort((m, n) => m.off - n.off);
  for (const t of threes.slice(0, 10)) {
    // the second try is for a code seen in a mirror
    const text = qrFrom(p, t.a, t.b, t.c) ?? qrFrom(p, t.a, t.c, t.b);
    if (text !== null) return text;
  }
  return null;
}

// the pairing page finds the reader here once this file is loaded
scanWith.read = readQr;
