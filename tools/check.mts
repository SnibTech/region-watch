// npm run check: the strict compiler over every project in tsconfig/ (one per page, because
// the scripts of a page share one global scope, as they do in the browser), then the gate,
// then that no JavaScript file is left, then the page's own test.
import { spawnSync } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const bin = (name: string): string => join(root, 'node_modules', name);
const run = (script: string, args: string[]): boolean => spawnSync(process.execPath, [script, ...args], { cwd: root, stdio: 'inherit' }).status === 0;
let ok = true;
for (const project of readdirSync(join(root, 'tsconfig')).filter((f) => f.endsWith('.json')).sort()) {
  ok = run(bin('typescript/bin/tsc'), ['-p', join('tsconfig', project)]) && ok;
}
ok = run(bin('eslint/bin/eslint.js'), ['.']) && ok;
// every script in the repository is TypeScript: none is kept as JavaScript beside it
// (looked for in the files themselves, so it holds in a copy of the source without git;
// left out are the folders the build and npm make, as .gitignore names them)
const MADE = new Set(['.git', 'node_modules', join('src-tauri', 'target'), join('src-tauri', 'gen'), join('src-tauri', 'pages')]);
function plainScripts(folder: string): string[] {
  return readdirSync(join(root, folder), { withFileTypes: true }).flatMap((entry) => {
    const path = join(folder, entry.name);
    if (entry.isDirectory()) return MADE.has(path) ? [] : plainScripts(path);
    return /\.(js|mjs|cjs|jsx)$/.test(entry.name) ? [path] : [];
  });
}
const left = plainScripts('');
if (left.length) console.error(`check: JavaScript files are left; every script here is TypeScript: ${left.join(', ')}`);
ok = !left.length && ok;
// the main window's page against a stand-in for the app: a watch being made is never lost
ok = run(join('tests', 'page', 'run.mts'), []) && ok;
// the page that pairs a browser: its camera's states, and its reader of QR codes against
// codes the app makes
ok = run(join('tests', 'pair', 'run.mts'), []) && ok;
ok = run(join('tests', 'scan', 'run.mts'), []) && ok;
process.exit(ok ? 0 : 1);
