// The main window's page played against a stand-in for the Rust side: the real ui/index.html
// and its script in jsdom, then tests/page/cases.ts. Every case must say KEPT.
// Each script is TypeScript, turned into JavaScript here as the build turns the page's
// (src-tauri/build.rs): only the types taken out, so this runs what the app ships.
// Part of `npm run check`; alone: node tests/page/run.mts
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Script } from 'node:vm';
import { transformSync } from 'esbuild';
import { JSDOM } from 'jsdom';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', '..');
const text = (...path: string[]): string => readFileSync(join(root, ...path), 'utf8');
const script = (...path: string[]): string => transformSync(text(...path), { loader: 'ts', target: 'es2022', charset: 'utf8', tsconfigRaw: '{}', sourcefile: path.join('/') }).code;

// the page as it is shipped, without its script tag: the scripts are run here, in order
const html = text('ui', 'index.html').replace(/<script[^>]*><\/script>/g, '');
const dom = new JSDOM(html, { runScripts: 'outside-only', pretendToBeVisual: true, url: 'http://localhost/' });
// what a browser has and jsdom does not
dom.window.structuredClone = structuredClone;
dom.window.Element.prototype.scrollIntoView = (): void => {};
const context = dom.getInternalVMContext();
// one global scope for all three, as the scripts of a page have: the cases read the page's
// own `view` and `draft`
for (const file of [['tests', 'page', 'stand-in.ts'], ['ui', 'app.ts'], ['tests', 'page', 'cases.ts']]) {
  new Script(script(...file), { filename: file.join('/') }).runInContext(context);
}
const lines: unknown = await new Script('window.done').runInContext(context);
if (!Array.isArray(lines)) throw new Error('the cases did not run');
const said = lines.map(String);
const lost = said.filter((line) => !line.startsWith('KEPT'));
if (process.argv.includes('--all') || lost.length) console.log(said.join('\n'));
console.log(`page: ${String(said.length - lost.length)} of ${String(said.length)} cases kept`);
dom.window.close();
process.exit(lost.length ? 1 : 0);
