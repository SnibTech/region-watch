// npm run check: the strict compiler over every project in tsconfig/ (one per page, because
// the scripts of a page share one global scope, as they do in the browser), then the gate.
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
process.exit(ok ? 0 : 1);
