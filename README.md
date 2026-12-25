# Velo

**A fast download manager for Windows 11.** Paste links or click in your browser. Velo does the rest.

[![Velo in action](docs/velo-preview.webp)](https://github.com/void-c0de/velo/raw/main/docs/velo-trailer.mp4)

[**⬇ Download Velo**](https://github.com/void-c0de/velo/releases/latest) · [Deutsch](README.de.md)

**Trailer with sound:**

https://github.com/user-attachments/assets/45b47da6-261e-4c13-80be-ede298d7a799

## What Velo does

- **Fast:** downloads each file over several connections and adapts to the server.
- **Resumes:** pausing, restarting or losing your connection costs nothing. Velo picks up where it left off.
- **File hosts:** recognises download pages by how they are built. You only solve the captchas.
- **Browser:** takes over downloads from Firefox, Chrome, Edge, Brave and Opera.
- **VPN protection:** pick your VPN and Velo downloads only through it. If it drops, Velo stops.
- **Archives:** checks ZIP, 7z and RAR, finds missing or damaged parts, downloads them again and extracts in the background, automatically if you like. Tries your saved passwords and can clear away the archive files afterwards.
- **Tidy:** drag downloads into order, move and rename files, queue, start times, speed limit, checksums. Nothing is downloaded twice.
- **Your look:** themes are only a starting point. Swap colors, background, every kind of button, progress bars, icons and window buttons one by one, or point at a part and pick another style. Glass is optional, and so are the wobble, genie and burn effects for the window.
- **English and German**, no ads, no account.

## Install

1. Get `Velo_…_x64-setup.exe` from the [download page](https://github.com/void-c0de/velo/releases/latest) and open it.
2. Windows will probably say “Windows protected your PC”, because Velo has no paid certificate. Choose **More info → Run anyway**.
3. Done. Velo finds new versions by itself: **Settings → Updates**.

### Browser extension

Velo brings it along: **Settings → Browser extension** shows your browsers and the next step for each. Or install it by hand:

**Firefox:** download `Velo-Firefox.xpi` from the download page, drag it into the Firefox window and choose **Add**.

**Chrome, Edge, Brave and Opera:**

1. Download `Velo-Chromium.zip` and extract it to a folder you will keep.
2. Open `chrome://extensions` (Edge: `edge://extensions`) and turn on **Developer mode**.
3. Choose **Load unpacked** and select the folder.

Start Velo once before you use the extension.

From extension 0.2.6 on it updates itself: Firefox asks this GitHub page, the other browsers pick up the version that comes with each Velo update. For that they must have loaded the folder from Velo’s settings, not the ZIP.

## Good to know

- Velo cannot bind the browser itself to your VPN. Only the block built into your VPN app gives full protection (“Lockdown mode” in Mullvad).
- Velo cannot download from video sites with their own player, or torrents, yet.
- Only download what you are allowed to.

Found a bug? Open an [issue](https://github.com/void-c0de/velo/issues). **Settings → Help → Copy for support** gives you an error log without file names, passwords or full addresses.

---

Build it yourself: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) · Licence: [MIT](LICENSE). Bundled for extracting: [7-Zip](https://www.7-zip.org), under its own licence.
