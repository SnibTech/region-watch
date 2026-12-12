<p align="center">
  <img src="src-tauri/icons/128x128.png" width="96" height="96" alt="">
</p>

<h1 align="center">Region Watch</h1>

<p align="center">
  <b>Know the moment a part of your screen changes.</b><br>
  Drag a box over anything on screen, or pick a window. Region Watch keeps an eye on it and tells you when it changes:<br>
  on the desktop, on your phone, or by sending a web request or running a command.
</p>

<p align="center">
  <a href="https://github.com/SnibTech/region-watch/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/SnibTech/region-watch?label=latest&color=F2A93B"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-7DDBA9"></a>
  <img alt="Runs on Windows, macOS and Linux" src="https://img.shields.io/badge/runs%20on-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-A3AAB4">
</p>

<p align="center">
  <a href="https://snibtech.github.io/region-watch/"><b>Website</b></a> ·
  <a href="https://github.com/SnibTech/region-watch/releases/latest"><b>Download</b></a> ·
  <a href="#install">Install</a> ·
  <a href="#use-cases">Use cases</a> ·
  <a href="#automate-webhooks-and-commands">Automate</a> ·
  <a href="#for-ai-agents-and-scripts">Agents</a> ·
  <a href="#on-your-phone">Phone</a> ·
  <a href="#build-it-yourself">Build</a>
</p>

<p align="center">
  <img src="docs/hero.svg" width="640" alt="A dashed box drawn around a status label in a window, and a notification saying the watched area changed.">
</p>

## Download

| System | File | Needs |
|---|---|---|
| **Windows** | [`Region.Watch_…_x64-setup.exe`](https://github.com/SnibTech/region-watch/releases/latest) | Windows 10 or 11, 64-bit |
| **macOS** | [`Region.Watch_…_aarch64.dmg`](https://github.com/SnibTech/region-watch/releases/latest) | Apple Silicon, macOS 12.3 or newer. Signed with a Developer ID and notarized by Apple. |
| **Linux** | [`Region.Watch_…_amd64.deb`](https://github.com/SnibTech/region-watch/releases/latest) or [`…_amd64.AppImage`](https://github.com/SnibTech/region-watch/releases/latest) | 64-bit. Tried on Ubuntu 24.04 (GNOME, KDE Plasma) and Fedora 45 (GNOME). |

Free, no account.

## Install

### On Windows

Run the `…_x64-setup.exe`. It installs for your user only and asks for no administrator rights. The installer is not code-signed yet, so Windows may show "Windows protected your PC": press **More info**, then **Run anyway**. Region Watch then lives in the tray, beside the clock.

### On a Mac

Open the `.dmg` and drag **Region Watch** to **Applications**. The first time you make a watch, macOS asks for the **Screen Recording** permission; allow it and open the app again. Newer versions of macOS may then ask once more, whether Region Watch may access the screen directly; choose **Allow**. Region Watch then lives in the menu bar.

### On Linux

**Ubuntu and Debian**, with the `.deb`. The first line finds the newest release's file:

```sh
url=$(curl -s https://api.github.com/repos/SnibTech/region-watch/releases/latest | grep -o 'https://[^"]*_amd64\.deb"' | tr -d '"')
curl -L -o region-watch.deb "$url"
sudo apt install ./region-watch.deb
```

Then open **Region Watch** from the applications menu. To remove it: `sudo apt remove region-watch`.

**Fedora and other distributions**, with the AppImage. Nothing is installed; the file is the app:

```sh
url=$(curl -s https://api.github.com/repos/SnibTech/region-watch/releases/latest | grep -o 'https://[^"]*_amd64\.AppImage"' | tr -d '"')
curl -L -o RegionWatch.AppImage "$url"
chmod +x RegionWatch.AppImage
./RegionWatch.AppImage
```

Keep the file where you want the app to live: it updates itself in place. To remove it, delete the file.

### Updates

On every system the app looks for a newer version and tells you. Nothing is downloaded until you press **Update now**; then it installs inside the app and starts again by itself. On Linux the `.deb` asks for your password to do so.

## Why

Some things only tell you they are done by looking different: a progress bar, a status label, a queue counter, a page that says "sold out". You can sit and stare, or you can draw a box around it and get on with your day.

Region Watch is small on purpose. It is not a screen recorder and has no cloud: it keeps one picture from before and one from after each change, in a folder on your computer.

## How it works

1. **Watch.** Drag a box on the screen, or pick a window. A window watch follows the window when it moves and still sees it behind other windows.
2. **When.** Say what counts: how much of the area must change, how long it has to stay changed, a colour it turns to or away from, and the hours and days it applies.
3. **Then.** A desktop notification, a notification on your phone, a web request you build yourself, a command on your computer, or any mix.

Then it sits in the tray (the menu bar on a Mac) and watches.

## Features

- **Before and after, not a recording.** History shows the two pictures side by side, how much changed, and what each action did.
- **Watches that follow a window.** The box is kept as a share of the window, so it holds its place through moves and resizes. Pick the part on the window itself at its real size, or on a larger picture of it. Minimized or closed, the watch waits and carries on when the window is back. Covered by other windows it is still watched, with one catch on Windows: a browser-based window (Chrome, Edge, many chat apps) stops drawing when it is completely covered, so leave a corner of it showing.
- **Conditions that cut the noise.** Ignore faint flicker, require the change to last, fire only on a colour, keep to working hours, set a quiet time between alerts.
- **Send a web request to any address or API.** Build it the way you would in an API client: method, parameters, headers and a JSON, form or text body, with values from the change dropped in as `{{watch.name}}` or `{{percent}}`. Ready-made starts for Discord, Slack, Telegram, ntfy and Home Assistant, with both pictures attached if you want.
- **Run a command or script.** Built the same way: the command, one argument per row, a folder, environment values, a time limit. No shell reads any of it, so a value from the change can never turn into extra arguments.
- **Move a watch, don't remake it.** Open a watch and press **Show on screen** to see its outline, drag or resize the area, or type exact numbers. Its history and actions stay.
- **Delete what you don't need.** One change, a selection, or a watch's whole history, with the pictures.
- **For AI agents and scripts.** Switched on in Settings, an agent on the same computer can make a watch, wait for a change and look at the pictures, over MCP or the command line. It cannot edit, delete or run anything. [How to connect one](#for-ai-agents-and-scripts).
- **On your phone, without an app.** With [Tailscale](https://tailscale.com), a private page shows your watches and their changes and sends notifications to the browser. Each phone is paired once with a code, and you choose which watches it sees and which notify it. It is never on the open internet.
- **Your pictures stay with you.** Nothing is sent anywhere unless you set up an action that sends it. Old changes are cleaned up after the days you choose.
- **Signed updates, on your word.** The app tells you when a newer version is out. Nothing is downloaded until you press **Update now**; the update then runs inside the app with a progress bar, and only files with the right signature are accepted.

## Use cases

| You are waiting for | Watch | When | Then |
|---|---|---|---|
| A render, export, build or download to finish | the progress bar | it stays changed for 10 seconds | notify the desktop and the phone |
| An app that has no notifications of its own | the unread badge or the top row | more than 2% changes | notify |
| A dashboard tile turning red | one tile | it turns to red | call the team chat's web address, pictures attached |
| A page you keep refreshing (stock, a booking slot, results) | the part that says "sold out" | it stays changed for 5 seconds | notify the phone |
| An overnight job that needs a next step | the status line | it turns to green, 22:00 to 06:00 | run your script |
| A waiting room or match queue | the waiting message, behind other windows | more than 20% changes | notify |

## Automate: webhooks and commands

Every watch can do more than notify. On its **When it changes** page, add up to five web requests and commands. Each has a **Test** button that shows what was sent and what came back, and History shows what every one did. Step-by-step guides on the website: [web requests](https://snibtech.github.io/region-watch/web-requests-guide.html) and [commands](https://snibtech.github.io/region-watch/commands-guide.html).

### Send a web request

Pick a method (GET, POST, PUT, PATCH, DELETE), type the address, and add parameters, headers and a body: JSON, a form, a form with the two pictures, or plain text. Anything ticked **Secret**, and the address itself, is shown as dots and never appears in History or on the phone page.

**Start from…** fills the card in for a service you already use:

| Start | What you paste in |
|---|---|
| Discord: a message, or a message with both pictures | the channel's webhook address |
| Slack: a message | the incoming webhook address |
| Telegram: a message, or both pictures | your bot's token and the chat id |
| ntfy: a notification | your topic |
| Home Assistant: a webhook trigger | your webhook address |
| Plain JSON | any address of your own |

Values from the change go anywhere in the address, a parameter, a header or the body. Each is written safely for the place it lands in.

| Written as | Becomes |
|---|---|
| `{{watch.name}}`, `{{watch.id}}` | the watch's name and id |
| `{{time}}`, `{{time.local}}`, `{{timeMs}}` | the time: `2026-01-31T14:05:09Z`, in your own time zone, or in milliseconds |
| `{{percent}}` | how much changed, in percent |
| `{{picture.width}}`, `{{picture.height}}` | the size of the pictures |
| `{{test}}` | `true` when you pressed Test |

So a Discord message is just:

```json
{ "content": "{{watch.name}} changed: {{percent}}% of the area, {{time.local}}" }
```

With "The change as JSON", the address receives this (or a multipart form with the two PNG files when you ask for the pictures):

```json
{ "app": "Region Watch", "test": false, "watch": { "id": "w1796860800000", "name": "Build status" },
  "time": "2026-12-10T02:14:07Z", "timeMs": 1796868847000, "percent": 64.2, "picture": { "width": 240, "height": 104 } }
```

An answer that says the page has moved is not followed, so put the final address in.

### Run a command

Choose the command, then give its arguments one per row; each row arrives as exactly one argument, whatever it contains. In arguments, `{{before}}` and `{{after}}` are the two picture files. Starts are included for playing a sound, running a PowerShell, shell or Python script, opening a file or app, and copying the after picture to a folder.

For example, a message to an ntfy topic with `curl`:

```
curl
  -d
  {{watch.name}} changed: {{percent}}%
  https://ntfy.sh/my-topic
```

The command also gets the facts in its environment:

```
REGION_WATCH_NAME=Build status
REGION_WATCH_ID=w1796860800000
REGION_WATCH_TIME=1796868847000
REGION_WATCH_PERCENT=64.2
REGION_WATCH_BEFORE=…/before.png
REGION_WATCH_AFTER=…/after.png
REGION_WATCH_TEST=0
```

It is started directly, never through a shell, and stopped after the time you set (60 seconds unless you change it, 10 minutes at most) with everything it started. Web requests and commands run at most once every 5 seconds and 30 times an hour; every change is still recorded. The full list, the limits and the retry rules are in [TECHNICAL.md](TECHNICAL.md#triggers-when-a-change-counts-and-what-it-does).

## For AI agents and scripts

An agent or a script on the same computer can use Region Watch: make a watch, wait for a change, and look at the before and after pictures. It is off until you tick **Settings → Let command line tools and agents on this computer use Region Watch**, and Region Watch has to be running.

It can list watches and open windows, make a watch, pause or resume one, wait for a change and read a change with its pictures. It cannot edit or delete anything, cannot add, change or run a web request or a command, and cannot change a setting. A watch it makes only records changes and notifies you.

### Connect an agent

With the switch ticked, **Connect an agent** under it shows the line for your computer, with a Copy button for each. Run one once in a terminal:

```
claude mcp add --scope user region-watch -- "<path>" mcp
codex mcp add region-watch -- "<path>" mcp
gemini mcp add -s user region-watch "<path>" mcp
```

`<path>` is the program itself:

| System | Path |
|---|---|
| Windows | `%LOCALAPPDATA%\Region Watch\region-watch.exe` |
| macOS | `/Applications/Region Watch.app/Contents/MacOS/region-watch` |
| Linux, .deb | `region-watch` |
| Linux, AppImage | the AppImage file itself |

For the Claude desktop app, Cursor, VS Code and other apps, put this in the app's MCP settings (in Claude: Settings → Developer → Edit Config, then quit and open Claude again):

```json
{ "mcpServers": { "region-watch": { "command": "<path>", "args": ["mcp"] } } }
```

The ChatGPT desktop app reads the same settings as Codex, so the `codex` line sets it up too.

The tools are `status`, `list_watches`, `list_windows`, `create_watch`, `pause_watch`, `wait_for_change` and `get_change`. When an agent asks for a change, its picture goes to that agent and through it to the AI service behind it; Region Watch itself still sends nothing anywhere.

### From a script

The same program answers on the command line with one line of JSON:

```
region-watch status
region-watch windows
region-watch add --name "Build" --region 100,250,400,120
region-watch wait Build --timeout 600
region-watch history Build --limit 5
```

Exit codes: 0 done (for `wait`: a change), 2 `wait` timed out, 3 Region Watch is not running or the switch is off, 1 anything else. A change smaller than the watch's threshold is not recorded, so watch a small area around what changes. Every command, answer and limit is in [TECHNICAL.md](TECHNICAL.md#from-the-command-line-for-scripts-and-agents).

## On your phone

1. Tick **Settings → Show on my other devices over Tailscale**. The page goes on at your computer's Tailscale address, on port 8443.
2. Press **Pair a device**, choose whether the device sees all watches or only some, and press **Show the code**. Scan the QR code with your phone. The code works once, for 10 minutes. If the page is already open on the device and says it is not paired (an iPhone page opened from the Home Screen always starts that way), press **Scan the code with the camera** there and point it at the code; the picture stays on the device.
3. On the page, press **Turn on notifications**, then choose with **Notify this device** which watches notify this phone. On an iPhone or iPad, add the page to the Home Screen first (Share, then Add to Home Screen) and open it from there.

Each browser is paired once. A browser that is not paired sees nothing, also when it is signed in to Tailscale as you, and a watch a device was not given does not exist for it. Settings lists the paired devices: change which watches each one sees, remove one, or forget them all.

The page lists your watches; each opens its own page with its changes and their before and after pictures, 30 at a time, and changes can be deleted there, one or several at once. It cannot create, edit, pause or delete a watch, change settings, or touch actions.

The page is there only while Region Watch runs: quit it, or switch the page off, and the address stops answering. If Tailscale restarts, the page comes back by itself. Something else already on port 8443 is left alone, and Settings says so. [How that is built](TECHNICAL.md#on-your-other-devices-over-tailscale).

New to Tailscale? [A short guide from nothing to a notification on your phone](docs/phone-guide.md).

## Good to know

- It compares pictures. It does not read text or numbers, so "tell me when the price is below 50" is not something it can do.
- A command you set as an action runs with your rights on your computer.
- Watching a single window works on Windows, macOS and Linux with X11. Bringing that window to the front, or picking a part on it, depends on what each system lets an app do.

### Windows

- Copy-protected video and a few games come out black and cannot be watched.

### macOS

- It needs the Screen Recording permission, which macOS asks for the first time you make a watch.
- The download is for Apple Silicon. There is no Intel Mac build yet.

### Linux

<img src="docs/shots/linux-wayland.png" width="640" alt="Region Watch on Ubuntu 24.04: a watch on the clock, three recorded changes and a desktop notification.">

- Watching a part of the screen works on Wayland, through the desktop's own screen sharing (you are asked once, and the desktop shows its sharing indicator while a watch runs), and on X11.
- Watching a single window needs an X11 session; Wayland does not let an app follow another app's window.
- On Wayland the app cannot know where its own window is, so its window lying over a watched area counts as a change.
- Where the desktop shows no tray icons (GNOME on Fedora, unless you add an extension), closing the window minimises it instead of hiding it. To quit, untick "Keep watching when the window is closed" in Settings and close the window.
- It has been tried on Ubuntu 24.04 and Fedora 45 in virtual machines, and used less than the Windows and Mac builds. If something breaks on yours, [say so](https://github.com/SnibTech/region-watch/issues).

## Build it yourself

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22.22.2, 24.15, or 26 and newer, and the [Tauri 2 prerequisites](https://tauri.app/start/prerequisites/) for your system.

```
git clone https://github.com/SnibTech/region-watch.git
cd region-watch
npm ci
npm run tauri dev       # run from source
npm run build           # installer on Windows, .app and .dmg on macOS, .deb and AppImage on Linux
```

On a Mac, `npm run tauri dev` runs inside your terminal, so macOS asks the terminal for the Screen Recording permission. [More about the Mac](TECHNICAL.md#macos).

## Test

```
cd src-tauri
cargo test                                # the unit tests
cargo test -- --ignored --nocapture       # also the ones that capture the real screen and ask the real Tailscale
```

To try a build by hand without touching your real watches, point it at an empty folder:

```
REGION_WATCH_DATA=/tmp/rw-test npm run tauri dev          # macOS, Linux
$env:REGION_WATCH_DATA = "$env:TEMP\rw-test"; npm run tauri dev   # Windows PowerShell
```

## Contribute

Ideas, bug reports and pull requests are welcome. The short version:

- **Found a bug?** [Open an issue](https://github.com/SnibTech/region-watch/issues) with your system, the app's version (bottom of Settings) and what you saw.
- **Want to change something?** For anything bigger than a small fix, open an issue first so we agree on the shape.
- **Sending code?** Keep it small and plain, add a test that fails without your change, and run `cargo test` before you push.

[CONTRIBUTING.md](CONTRIBUTING.md) has the details, and [TECHNICAL.md](TECHNICAL.md) explains where everything lives.

**Found a security problem?** Please do not open a public issue. Use [Report a vulnerability](https://github.com/SnibTech/region-watch/security/advisories/new) on GitHub.

## License

[MIT](LICENSE). Made by [Nando Sangenetto](https://github.com/NandoSangenetto).
