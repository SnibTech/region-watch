# Region Watch on your phone, with notifications

A short guide: get told on your phone when something on your computer's screen changes. It uses [Tailscale](https://tailscale.com), a free private network between your own devices, so nothing is put on the open internet and no phone app is needed.

About 10 minutes the first time.

## What you need

- Region Watch on the computer ([download](https://github.com/SnibTech/region-watch/releases/latest)).
- A Tailscale account. The free plan is enough.
- Tailscale on the computer and on the phone, both signed in as the same person.

## 1. Set up Tailscale

1. Install Tailscale on the computer from [tailscale.com/download](https://tailscale.com/download) and sign in.
2. Install the Tailscale app on the phone and sign in with the same account.
3. In the [Tailscale admin console](https://login.tailscale.com/admin/dns), under **DNS**, turn on **MagicDNS** and **HTTPS Certificates**. Browsers only allow notifications from a page with a real certificate, and this is what gives your computer one.
4. Linux only, once: let your user change what Tailscale serves.

   ```sh
   sudo tailscale set --operator=$USER
   ```

## 2. Make a watch

1. Open Region Watch and press **+ New watch**.
2. Pick **Part of the screen** and drag a box over what you want to keep an eye on, or pick **A window**.
3. Leave the notification on and press **Save**. The watch now runs, also with the window closed.

The phone has its own switch on the page: from version 0.6.1 it is told even when **Settings → Desktop notifications** is off on the computer.

## 3. Switch on the phone page

1. In Region Watch open **Settings** and tick **Show on my other devices over Tailscale**.
2. After a moment the page's address appears. It looks like `https://your-computer.your-tailnet.ts.net:8443/`.
3. Press **Pair a device**. Under **This device sees** keep **All watches, also new ones**, or choose **Only these** and tick the watches.
4. Press **Show the code**. A QR code appears; it works once, for 10 minutes. **New code** makes another.

If the switch is greyed out, the line under it says why: Tailscale is not installed, not connected, or HTTPS certificates are off (step 1.3).

## 4. Pair the phone and turn on notifications

**Android**

1. Check that Tailscale is connected on the phone.
2. Point the camera at the QR code and open the page in Chrome. The phone is now paired.
3. Press **Turn on notifications** at the top and allow them.

**iPhone and iPad**

1. Check that Tailscale is connected on the phone.
2. Point the camera at the QR code and open the page in Safari. The phone is now paired.
3. Tap **Share**, then **Add to Home Screen**.
4. Open Region Watch from the Home Screen. Only there does the button exist.
5. Press **Turn on notifications** and allow them.

The button then reads **Notifications on**, and each watch gets a bell to switch its notifications on or off for this phone. A browser that is not paired only sees one sentence asking to pair it. Each browser is paired once; in Settings, **Paired devices** lists them, with **Remove** and **Forget all devices**.

Updated from 0.6.1 or older? Pair each phone once; its notifications come back after one press on **Turn on notifications**.

## 5. Try it

In Settings on the computer, press **Test** beside the address. The phone should get "This is a test" within a few seconds. Then change something inside your watch's area: the phone gets "*watch name* changed", and a tap opens the before and after pictures.

## What the phone page can do

- Show the watches this device was given and how they are doing. Each watch opens a page with its changes and their pictures.
- Turn its own notifications on and off, for all watches or one by one.
- Delete changes of the open watch: one by its bin, or several with **Select**.

It cannot create, edit, pause or delete a watch, change a setting, or touch an action.

## Good to know

- **Who can open it:** only devices signed in to Tailscale as you, in a browser you paired. The page is on your tailnet only while Region Watch runs. Other people on your tailnet get "Only the owner of this computer can open Region Watch".
- **The phone needs Tailscale to open the page**, but not to receive a notification: those arrive through the phone's normal notification service. The pictures load once Tailscale is connected.
- **The computer has to be on and Region Watch running.** A sleeping computer watches nothing.
- **Fewer notifications:** set a quiet time on the watch (for example 5 minutes), raise how much has to change, or have it count only when the change stays.
- **Switching it off:** untick the setting. The page stops at once and Region Watch removes its entry from Tailscale. The phone is remembered, so ticking it again brings the notifications back.

## When it does not work

| What you see | What to do |
|---|---|
| The switch is greyed out | Read the line under it; usually Tailscale is not connected or HTTPS certificates are off. |
| "Tailscale only lets the administrator change what it serves" | Linux: run the command from step 1.4. |
| The page does not open on the phone | Connect Tailscale on the phone, signed in with the same account as the computer. |
| "Only the owner of this computer can open Region Watch" | The phone is signed in to Tailscale as someone else. |
| No **Turn on notifications** button on an iPhone | Add the page to the Home Screen and open it from there. |
| No button elsewhere | The page says why in one sentence; a private window cannot show notifications. |
| Test says no browser has turned on notifications | Press **Turn on notifications** on the phone first. |
| The test arrives but changes do not | Check the watch notifies, **Desktop notifications** is ticked, and its quiet time is not holding it back. |

How it is built: [TECHNICAL.md](../TECHNICAL.md#on-your-other-devices-over-tailscale).
