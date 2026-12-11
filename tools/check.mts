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
const plain = spawnSync('git', ['ls-files', '--cached', '--others', '--exclude-standard', '--', '*.js', '*.mjs', '*.cjs', '*.jsx'], { cwd: root, encoding: 'utf8' });
const left = plain.stdout.split(/\r?\n/).filter(Boolean);
if (plain.status !== 0) console.error('check: git could not list the files, so whether a JavaScript file is left was not checked.');
if (left.length) console.error(`check: JavaScript files are left; every script here is TypeScript: ${left.join(', ')}`);
ok = plain.status === 0 && !left.length && ok;
// the main window's page against a stand-in for the app: a watch being made is never lost
ok = run(join('tests', 'page', 'run.mts'), []) && ok;
process.exit(ok ? 0 : 1);
