# Contributing to Region Watch

Thanks for wanting to help. Region Watch is a small app and wants to stay one, so the bar for a change is: it makes the app more useful or more reliable without making it harder to understand.

## Reporting a bug

[Open an issue](https://github.com/SnibTech/region-watch/issues) and say:

- your system and its version (Windows 11, macOS 15 on Apple Silicon, Ubuntu 24.04 on Wayland…);
- the app's version, from the bottom of Settings;
- what you did, what you expected and what happened;
- for a watch that misbehaves: region or window watch, its interval and its "When it changes" settings.

Pictures help, but look at them first: a screenshot of your screen may show things you do not want to publish.

A security problem does not belong in a public issue. Use [Report a vulnerability](https://github.com/SnibTech/region-watch/security/advisories/new).

## Suggesting a feature

Open an issue and describe the situation you are in, not only the feature. "I wait for X and miss it because Y" is the most useful kind of request.

## Sending a change

1. For anything bigger than a small fix, open an issue first.
2. Fork, make a branch, and keep the change to one thing.
3. Run it from source and try it by hand (see below).
4. Add or update a test. A fix comes with a test that fails without it.
5. Run `npm run check` (types, lint, and the main window's page played against a stand-in for the app; a case that says LOST means a watch being made or edited can be lost without the question) and `cargo test` in `src-tauri`. If you can, also `cargo test -- --ignored`, which captures the real screen.
6. Open a pull request that says what changed, why, and what you tested on which system. Say plainly what you could not test.

### Setting up

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22.22.2, 24.15, or 26 and newer, and the [Tauri 2 prerequisites](https://tauri.app/start/prerequisites/). Run `npm ci` once before any `cargo build` or `cargo test`: the pages are made from TypeScript by a tool it installs.

```
npm ci
npm run tauri dev
```

Set `REGION_WATCH_DATA` to an empty folder so a test run keeps its settings and pictures away from your real ones.

### Where things are

[TECHNICAL.md](TECHNICAL.md#layout) lists every source file and what it does. In short: `src-tauri/src` is the Rust side (capture and compare, triggers, the page for other devices, updates, settings), `ui/` is the window in plain HTML, CSS and JavaScript with no build step, and `docs/` is the website.

### Style

- Plain code over clever code. No new dependency without a reason that fits in a sentence.
- The window and the page for other devices are strict TypeScript with no framework: no `any`, no ignore comments. What ships is the same script with the types taken out. Text that did not come from the app itself goes through `esc()` before it reaches `innerHTML`.
- Words on screen are short, say what happens, and avoid jargon.
- A comment says why, not what.
- Code for one system sits behind `cfg(target_os = …)` so the others build unchanged.

### Things that must stay true

These are the promises the app makes. A change that breaks one will not be merged.

- The page for other devices can look, switch its own notifications and delete a single change, and nothing else. Nothing reachable from the network can create, change or run an action, or change a watch or a setting.
- A web request never follows a redirect, and its address and anything ticked Secret never reach History, the log or the page.
- A command is started directly, never through a shell, and nothing from the screen or the network goes on its command line.
- The page is only served through Tailscale to the owner's own login, never on the open internet.
- Pictures leave the computer only through an action the user set up.
- Nothing installs by itself, and only signed update files are accepted.
- Secrets in a web address are never shown in History, the log or the page.

## Releases

Releases are made by the maintainer. The steps are in [TECHNICAL.md](TECHNICAL.md#making-a-release-the-updater-can-find).

## License

By contributing you agree that your contribution is licensed under the [MIT license](LICENSE).
