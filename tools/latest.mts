// Prepares the files of a release that the app's updater reads.
//
//   node tools/latest.mts <out folder> <Windows setup.exe> [macOS .app.tar.gz] [Linux .AppImage] [Linux .deb]
//
// A file that is not there yet is given as "-".
//
// Copies each file into the out folder under the name it gets on GitHub, signs it with the
// updater key, and writes latest.json. Upload everything in the out folder to the release
// v<version>; the release must be a full release, not a pre-release, or the app cannot find it.
//
// The private key is read from the file named by REGION_WATCH_UPDATER_KEY, or from
// ~/.tauri/region-watch-updater.key. It is never printed and never belongs in the repository.
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const [first, windows, ...rest] = process.argv.slice(2);
const [mac, appimage, deb] = rest.map((file) => (file === '-' ? undefined : file));
if (!first || !windows) {
  console.error('usage: node tools/latest.mts <out folder> <Windows setup.exe> [macOS .app.tar.gz] [Linux .AppImage] [Linux .deb]');
  process.exit(2);
}
const key = process.env.REGION_WATCH_UPDATER_KEY || join(homedir(), '.tauri', 'region-watch-updater.key');
if (!existsSync(key)) {
  console.error(`The updater key is not at ${key}. Without it no update can be signed.`);
  process.exit(1);
}
const out: string = first;
/// The version the app is built as, from its own settings.
function versionNow(): string {
  const conf: unknown = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
  const found: unknown = typeof conf === 'object' && conf !== null ? Reflect.get(conf, 'version') : undefined;
  if (typeof found !== 'string' || !found) {
    console.error('src-tauri/tauri.conf.json names no version.');
    process.exit(1);
  }
  return found;
}
const version = versionNow();
const base = process.env.REGION_WATCH_UPDATE_BASE || `https://github.com/SnibTech/region-watch/releases/download/v${version}`;
mkdirSync(out, { recursive: true });

interface Signed { signature: string; url: string }
function signed(file: string, name: string): Signed {
  const copy = join(out, name);
  copyFileSync(file, copy);
  // the key goes by its file only, never by value
  const others = Object.fromEntries(Object.entries(process.env).filter(([name]) => name !== 'TAURI_SIGNING_PRIVATE_KEY'));
  const env = { ...others, TAURI_SIGNING_PRIVATE_KEY_PATH: key, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env['TAURI_SIGNING_PRIVATE_KEY_PASSWORD'] ?? '' };
  // The Tauri command line through node itself, its arguments as a list: no shell reads the path.
  const run = spawnSync(process.execPath, [join(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js'), 'signer', 'sign', copy], { cwd: root, env, stdio: ['ignore', 'ignore', 'inherit'] });
  if (run.status !== 0 || !existsSync(copy + '.sig')) {
    console.error(`Could not sign ${name}.`);
    process.exit(1);
  }
  return { signature: readFileSync(copy + '.sig', 'utf8').trim(), url: `${base}/${name}` };
}

const platforms: Record<string, Signed> = { 'windows-x86_64': signed(windows, `Region.Watch_${version}_x64-setup.exe`) };
if (mac) platforms['darwin-aarch64'] = signed(mac, `Region.Watch_${version}_aarch64.app.tar.gz`);
// On Linux the app asks for the kind of file it was installed from.
if (appimage) platforms['linux-x86_64-appimage'] = signed(appimage, `Region.Watch_${version}_amd64.AppImage`);
if (deb) platforms['linux-x86_64-deb'] = signed(deb, `Region.Watch_${version}_amd64.deb`);
const latest = { version, notes: `https://github.com/SnibTech/region-watch/releases/tag/v${version}`, pub_date: new Date().toISOString(), platforms };
writeFileSync(join(out, 'latest.json'), JSON.stringify(latest, null, 2) + '\n');
console.log(`latest.json for ${version}: ${Object.keys(platforms).join(', ')}`);
