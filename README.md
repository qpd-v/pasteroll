# Pasteroll

A local, encrypted clipboard history you scroll at the pointer — with an optional, strictly read-only MCP server for sharing chosen clips and screenshots with coding agents. Copy as usual; when you need an earlier clip, press **Ctrl+Shift+middle-click**, scroll through your history right where you are working, paste a whole clip or partial selection, or choose **Share with agent…** (`Ctrl+Shift+A`) to share only selected items temporarily while keeping the rest of your clipboard private.

**Status: public beta.** Windows is at `0.1.0-beta.28`; Linux (X11 and experimental GNOME 46 Wayland) stays on `0.1.0-beta.26`. Expect rough edges and please [report them](https://github.com/qpd-v/pasteroll/issues).

| | Windows 10 / 11 | Linux (X11) |
|---|---|---|
| Published download | [Setup EXE](https://pasteroll.com/downloads/pasteroll-0.1.0-beta.28-windows-x64-setup.exe) · [Portable ZIP](https://pasteroll.com/downloads/pasteroll-0.1.0-beta.28-windows-x64-portable.zip) | [Static archive](https://pasteroll.com/downloads/pasteroll-0.1.0-beta.26-linux-x86_64.tar.gz) · [Debian/Ubuntu .deb](https://pasteroll.com/downloads/pasteroll_0.1.0-beta.26_amd64.deb) |
| Tray icon | yes (includes *Agent access…* and *Search shared items…*) | StatusNotifier (KDE, GNOME with AppIndicator, Ubuntu) or XEmbed |
| Local MCP (`pasteroll mcp`) | yes (stdio; temporary handoffs + Settings UI) | yes (stdio; shared Rust core & CLI; native Settings UI pending) |
| Wayland | n/a | experimental GNOME 46; separate packages and setup below |
| macOS | not available | |

[Agent setup & permissions](https://pasteroll.com/agents/) ·
[Release notes and testing status](https://github.com/qpd-v/pasteroll/releases/tag/v0.1.0-beta.28) ·
[one SHA256SUMS for all six packages](https://pasteroll.com/downloads/SHA256SUMS)


## Beta.19 improvements

The **Agent brain (MCP)** is now on Windows and Linux. Linux also catches up from beta.4: the
*No Bloat* look, multi-paste, the image editor, favorite tiles and colours, rolls, dragging the
carousel, pinning it open and the agent brain are in the X11 and experimental GNOME 46 Wayland
packages. GNOME needs the matched protocol-4 companion.

## Beta.4 improvements

Windows adds transparent roll branding, About/version information, single tray click
for history and double click for Settings. Both platforms include freehand OCR areas
in the regular expanded image viewer, copied viewer text in history, and immediate
carousel refresh when returning from the viewer. The original image stays unchanged.
GNOME 46 gets corrected mixed-scale monitor geometry and full-resolution viewer
transfers. Linux has tray, panel and About controls in beta.19.
Linux OCR accuracy remains inconsistent; recognition improvements are deferred too.

## Experimental GNOME 46 Wayland support

Native GNOME 46 Wayland support uses a matched protocol-4 Shell companion.
Ctrl+Shift+middle-click requires the optional administrator-enabled host input helper;
explicit keyboard mode uses Ctrl+Shift+Space. See [GNOME setup](extensions/INPUT_HELPER.md).
**Mixed-scale display/viewer/editor checks passed on one Pop!_OS GNOME 46 setup.**
Further manual acceptance, including physical mouse-helper, login/lock and suspend
checks, is deferred; this remains experimental. Automated
headless sessions and synthetic kernel input passed; treat this backend as experimental.
Other GNOME versions and other Wayland compositors are not supported.

- [GNOME 46 experimental archive](https://pasteroll.com/downloads/pasteroll-0.1.0-beta.26-linux-x86_64-gnome-development.tar.gz)
- [GNOME 46 experimental Debian/Ubuntu package](https://pasteroll.com/downloads/pasteroll_0.1.0-beta.26_amd64-gnome-development.deb)

The X11 and GNOME Debian packages are alternatives, not coinstallable. The GNOME
helper stays disabled after a fresh package install. The development suffix identifies
the experimental packages; it does not indicate broader Wayland compatibility.

## Features

- **Two looks**: *Complete* (everything on show) or *No Bloat* (just the current clip, in a
  smaller window; every feature still works from the keyboard and its controls appear when you
  use them). Switch from the tray menu or Settings.
- **Scroll your history** with the mouse wheel or arrow keys; the carousel opens at the pointer.
- **Search as you type** (file names too) and filter by Text, Document, Image, Video, Audio,
  Compressed, Favorites, or filters you define.
- **Partial paste**: double-click a word or drag across text in the preview, then Enter pastes
  only the selection.
- **Expanded viewer**: the card's Expand button (or Ctrl+E) grows a clip into a large window:
  long text to read and search, pictures to zoom and pan, Save as, Info, and Extract text (OCR, on
  this computer). F11 for fullscreen, Esc to shrink it back.
- **Favorites as tiles**: favorite clips also show as small square tiles between the search bar and
  the list (a picture's tile is the picture cropped to a square; text, files, video and audio get a
  symbol). Click a tile to paste it; rest the pointer on it for a second to see the whole clip in a
  popup that follows the pointer; right-click to paste, remove it from favorites or colour it. The
  colours are kept in `pin-colors.txt` in the data folder.
- **Move the carousel**: press on an empty part of it (the margins and the gaps between things) and
  drag it anywhere on the screen. Clicking elsewhere still pastes there and closes it, as usual.

- **Rolls**: separate collections of clips that you roll through left and right, with a slide
  between them, the way you roll through clips. The main roll is your history and new copies always
  land there. Two rolls are built in, **LEFT** and **RIGHT**, one on each side of Main (Settings can
  hide them; nothing deletes them or the clips in them). Right-click a clip (or several chosen ones),
  pick **Move to roll**, and choose a roll, or **New left roll... / New right roll...** to name a new
  one on that side of Main (leave the name empty and it is called New roll 1, New roll 2...). Settings
  makes, renames and removes your own rolls, puts each one on the side of Main you want, orders them,
  and can add a **Most used** roll (what you paste most) and an **Images** roll (every picture clip).
  Right-clicking a clip opens its menu without choosing it, so the card stays as it was. The footer
  shows the roll you are on, centered, and flashes a black arrow while it rolls. Roll with Ctrl+Left /
  Ctrl+Right while the carousel is open, by clicking the left or right part of the footer, or with the
  sideways clicks of a tilt wheel (Logitech's thumb wheel, a tilting scroll wheel); Settings lets you
  choose the keys and what each sideways click does. Search, filters, choosing and pasting work in
  every roll. Clips in a custom roll are not removed by the limits, like favorites. A pinned-open
  carousel rolls with the tilt wheel over it.
- **Temporary agent handoffs & local MCP (`pasteroll mcp`)**: select one clip, a Multi-paste selection,
  or a saved Batch and choose **Share with agent…** (`Ctrl+Shift+A`) to review and freeze an encrypted
  30-minute handoff for Codex, Claude Code, OpenCode, or ChatGPT desktop (STDIO). Defaults strictly to
  text and file names only—full file paths, existing local OCR text, full pictures, and source-app
  metadata each require explicit opt-in toggles. Local secret detection withholds likely credentials
  by default. Built into the same executable with no network listener and zero write tools.

- **Pin it open**: the pin button in the search bar (or Ctrl+K) keeps the carousel on top of the other
  windows while you use them. The keyboard and the wheel go back to the window you are using; the wheel
  over the carousel turns it, the bar's Paste button and the favorite tiles paste into the window that
  is in front, and the pin button closes it. Multi-paste works with the mouse (the Multi-paste button
  chooses clips, Paste pastes them, Ctrl+click Paste opens the options card). There is no typing into
  the search box, and no expanded viewer or image editor, while it is pinned open. Press the open
  gesture to bring a fresh carousel to the pointer instead.
- **Advanced Image Paste**: Ctrl+click the current image clip to open it in the editor, or
  hold Ctrl (the key is a setting) while clicking the desktop or any window with an image chosen.
  The picture grows into an editor instead of being saved or pasted at once:
  outline, resize, crop, rounded corners, drop shadow, background removal or fill, padding, rotate
  and flip, drawing and writing on the picture (pen, brush, circle, arrow, text), PNG / JPG / WebP / BMP with quality, a file name and folder of your choice (Settings sets
  the folder pictures go to unless you pick another; it starts as the Desktop), undo and
  redo, and presets you can reuse. In a window you choose what is pasted: the picture, the saved
  file's path, or its name. A plain click still saves (desktop) or pastes (window) the picture
  immediately. The clip itself is never changed.
- **Several clips at once** (Complete mode): Ctrl+click text and file clips in the list to choose them
  (Ctrl+Shift+click chooses everything from the last one you chose). With Multi-paste off and no clips selected, Ctrl+clicking the current image opens
  Advanced Image Paste. Ctrl+clicking an inactive clip starts Multi-paste with both it and the active
  clip selected. The Multi-paste button starts with an empty selection. The **Multi-paste** button beside the filter makes a plain click
  choose any clip (Shift+click for a range; press the button again to go back to normal clicks).
  clicks). Ctrl+M turns Multi-paste on from the keyboard; then hold Shift and press Down (or Up) to
  choose the clip shown and the ones you walk to (walking back takes them out again), or hold Ctrl and
  press the arrows to add each clip you land on, Space chooses the clip shown, and Ctrl+A chooses
  everything in the list. Then click where they should go (or press Enter) to
  paste them one per line, in the order you chose them (the result is also kept in history, with a badge).
  **Hold Ctrl while you click where they should go** (or press Ctrl+E with Multi-paste on) to open a
  small options card first: what joins the clips (new line, space, comma, tab or nothing), a list style
  (plain, numbered, bulleted) and the order, with a preview; Enter or Paste pastes, Copy copies, Esc goes
  back. Ctrl+C, or right-click and Copy, puts them on the
  clipboard instead. Image-only selections paste as a batch of separate images. Choose text/file clips separately from
  image clips. Esc clears the choice.
  While Multi-paste is on, or any clip is chosen, the tall card of the clip shown collapses into a
  one-line row so the whole list is rows (it opens again when the choice is cleared). A picture clip's
  one-line row ends in a small picture of it.
- Make clips **favorites** (Ctrl+F, or the star) so they are never removed automatically. Settings has a
  **Clear history** button (it keeps favorites and asks first).
- **Recycle bin**: deleted clips can be brought back (Ctrl+Z, or the Recycle bin filter) for 30
  days; Shift+Delete deletes for good.
- **Images and files** are kept too, with fast cached previews.
- **Private by design**: stored encrypted on your computer; your clipboard is never sent anywhere
  (see [PRIVACY.md](PRIVACY.md)).
- **Update check (Windows, optional)**: off until you say yes. Once a day it asks GitHub whether a
  newer version exists (the answer is a short note signed by the maintainer) and tells you once per
  new version. Turn it on or off in Settings, which also has **Check for updates now** and shows when
  the last check was; or check by hand from the tray menu. Checking, what is new, the download (with a
  progress bar and a Cancel button) and installing all happen in one **update window** that follows
  Windows' light or dark mode, instead of a series of notifications. Nothing is downloaded until you
  click **Download and install** in it (it also offers **Skip this version**); then the update
  is checked against the maintainer's signature before it runs, and your history and settings are
  kept (Setup installs, all-users installs with Windows' administrator prompt, and portable copies
  all update this way). If the installer fails, the previous version is started again and says so.
- **Skips password managers** that mark their copies as sensitive, and programs you exclude.
- **Terminal safe**: asks for a second Enter before pasting several lines into a terminal.
- **Adjustable size**: 50 % to 200 % in Settings.
- Starts with your session only if you turn that on.

## Install

### Windows

1. Download `pasteroll-0.1.0-beta.28-windows-x64-setup.exe` and `SHA256SUMS` from the
   [beta.28 release](https://github.com/qpd-v/pasteroll/releases/tag/v0.1.0-beta.28) and
   [verify the checksum](#verify-your-download).
2. Run the setup wizard. **Only for me** is the default and needs no administrator rights;
   **For all users** needs UAC. Start menu is on by default; desktop shortcut and autostart are off.

For portable use, extract `pasteroll-0.1.0-beta.28-windows-x64-portable.zip` and run `pasteroll.exe`.
Its included `portable.txt` keeps application data in the adjacent `data` folder.

> **"Windows protected your PC"**: the beta is **not code-signed yet**, so SmartScreen shows
> this for new programs. Click **More info â†’ Run anyway** after checking the checksum. Some
> antivirus programs are also wary of anything that watches the keyboard and clipboard (which a
> clipboard manager must); the source is here for you to read and build yourself.

### Linux

```sh
tar xzf pasteroll-0.1.0-beta.26-linux-x86_64.tar.gz
cd pasteroll-0.1.0-beta.26-linux-x86_64
./install.sh              # per-user: ~/.local/bin, menu entry and icon
pasteroll run
```

For all users, use `sudo ./install.sh --system`. On Debian/Ubuntu, an alternative is
`sudo dpkg -i pasteroll_0.1.0-beta.26_amd64.deb`. Neither installer enables autostart.
Remove an archive install with `./install.sh --uninstall` (add `--system` and sudo for a system
install), or a Debian package with `sudo dpkg -r pasteroll`. These operations keep history/settings.
The app's own `install` and `uninstall` commands manage per-user installs only.

Optional: Extract text needs `tesseract-ocr`, and Save as and Ctrl+S use `zenity` or `kdialog`
(without one, clips are saved to the Desktop).

The standard Linux packages above need an **X11 session**. Ubuntu and Fedora log in to Wayland by default: choose
"Ubuntu on Xorg" (or "GNOME on Xorg") from the gear icon on the login screen. For native GNOME 46 Wayland windows, use the experimental packages and companion setup above.
The X11 backend does not provide full native Wayland support.

## Use

| | |
|---|---|
| **Ctrl+Shift+middle-click** | open the carousel at the pointer |
| mouse wheel / â†‘ â†“ | move through clips |
| type | search |
| Tab | choose a filter |
| Enter, or click the target | paste |
| Ctrl+S (changeable in Settings) | save the clip shown as a text file, file list or PNG picture |
| double-click / drag in the preview | select part of a clip to paste |
| Ctrl+F | make a clip a favorite, or remove it |
| Ctrl+K | pin the carousel open (on Windows) |
| Ctrl+Shift+A | open **Share with agent…** review panel for the shown clip, selection, or saved Batch |
| Delete / Ctrl+Z | move a clip to the recycle bin / bring it back |
| Shift+Delete, Shift+click on the bin button | delete for good (asks first) |
| Ctrl+E, or the card's Expand button | open the expanded viewer |
| Esc | close |

**No Bloat** is a look, not a smaller program. The carousel shows only the clip, with no list and
no buttons on the card, and every key above still works: typing brings up the search bar, Tab the
filter menu, Ctrl+F marks the clip with a star, Delete and Ctrl+Z talk in the message line, and
Ctrl+E opens the expanded viewer. Choose it from the tray menu (right-click) or in Settings.

In the expanded viewer:

| | |
|---|---|
| Left / Right | previous / next clip (the carousel keeps its place) |
| wheel, arrows, Page Up/Down, Home/End | scroll or pan |
| Ctrl+wheel, + / -, 0, 1 | zoom pictures, fit, real size |
| Ctrl+F, or just type | find in the clip; Enter or F3 for the next match |
| Ctrl+C / Enter | copy (the selection, or the whole clip) / paste |
| Save shortcut (Ctrl+S by default), Ctrl+I | save as, info |
| F11 | fullscreen |
| Esc | leave fullscreen, then close the viewer |

### Advanced Image Paste

With an image in the carousel, hold **Ctrl** and click the image clip to open it in Advanced Image
Paste. A plain click on the desktop saves it as a PNG right away, and a plain click in a window
pastes it. To edit while choosing a destination, hold **Ctrl** and click the desktop or any window
(Settings lets you pick Shift or Alt instead). The click also reaches the window you click, so a
Ctrl+click can do what it normally does there, such as follow a link; pick another key in Settings
if that gets in the way.

| | |
|---|---|
| Draw and write | pen, soft brush, empty circle and arrow in any colour (a palette or a hex code) and thickness; text in an installed font, with the colour of each part changeable (select part of it, then pick a colour); Remove last and Clear all. Marks follow the picture through crop, rotate and resize and are never part of a preset |
| Crop | drag the handles on the picture, or type a size; lock a shape (1:1, 4:3, 3:2, 16:9, 9:16 or the original's) |
| Resize | by pixels or percent, keeping the proportions or not |
| Rotate and flip | any angle, 90 degree turns, flip sideways or upside down |
| Rounded corners | any radius, square, or fully round |
| Outline | any colour (a palette or a hex code), any thickness |
| Drop shadow | colour, opacity, blur, distance and direction |
| Background | keep, fill see-through parts, remove the background that touches the edges (with a tolerance), or replace it |
| Padding | the same on every side or different on each, with a colour |
| Format and quality | PNG (compression), JPG (quality), WebP (lossless), BMP |

When the destination is a window, the Format and quality section opens first with **Paste as**:
**Image** pastes the edited picture itself (as a PNG, nothing is saved), **Path** saves the file and
pastes its path (in quotes when it has spaces), and **File name** saves it and pastes only the name.
It starts on Image, or on Path in a terminal, and you can change it for each paste. On the desktop
the picture is saved as a file.

The bar at the bottom holds the file name, the folder to save into (the Desktop unless you choose
another; it is remembered until you change the folder in Settings) and **Paste Image** (or **Paste Path** / **Paste Name**). **Cancel**, Esc or the back arrow return to the
carousel without saving. Undo and redo (Ctrl+Z, Ctrl+Y) and **Reset all** are at the top, next to
**Presets**: save the current settings under a name and apply them to any picture later (a
preset keeps everything except the crop). Enter pastes; while you type in a box Enter finishes the
typing instead. The editor is modal: clicks outside it do nothing, and it closes after ten
minutes without input.

Tray icon: pause recording, the two looks, Settings, open data folder, About, check for updates
(Windows) and quit. Settings has the look, the optional update check, the history limits,
carousel size, the shortcuts that roll and save, the key for the image editor, programs to ignore
and custom filters.

### Command line

```
pasteroll run | status | config [show|path|init|set KEY VALUE] | exclude PROGRAM
          | brain [status|on|off|confirm|clear-rolls|clear-handoff|add ROLL|remove ROLL]
          | mcp | mcp-config | mcp-schema
          | clear --yes | repair --yes | rotate-key | key-export --out FILE | key-import --in FILE
          | stop | install | uninstall [--remove-data --yes] | autostart [on|off] | --version
```

### Coding agents (MCP)

`pasteroll mcp` is a local, strictly read-only MCP server over stdio. It is built into the same executable,
opens no network port, and exposes zero tools that write, copy, paste, or delete anything.

- **Off by default, empty allowlist (`beta.28` source):** new profiles start with `enabled = false` and
  `rolls = []`. Enabling Agent access alone grants **zero clips**. Upgraded configs from older versions
  pause access until you explicitly run `pasteroll brain clear-rolls` (recommended) or `pasteroll brain confirm`
  (or review them in **Settings → Agent access**).
- **Published `beta.27` (Windows) / `beta.26` (Linux) note:** if you are running a previously released
  binary, run `pasteroll brain status`, `pasteroll brain off`, `pasteroll brain remove Main`, add only
  a curated roll, verify `pasteroll brain status`, and only then run `pasteroll brain on`.
- **Temporary handoff workflow (`beta.28` source):** select one clip, a Multi-paste selection, or a saved
  Batch in Pasteroll and choose **Share with agent…** (`Ctrl+Shift+A` or right-click menu). Review
  exactly what will be visible, optionally remove items or opt into full paths, existing local OCR text,
  pictures, or source-app metadata, and confirm. Contents are frozen encrypted in SQLite for 30 minutes
  (configurable) with generation-scoped handles (`h1:1`) that invalidate on replacement, expiry, deletion,
  or **Clear shared items**.
- **Read-only MCP tools (`beta.28` source):** `brain_status`, `brain_list` (bounded metadata and optional
  previews, never PNG bytes, defaulting to the active handoff), `brain_read`, `brain_search` (multi-word
  AND search across authorized text, file names, and opted-in OCR), and `brain_get` (`id` or `ids` array,
  with total response budget and oversized image OCR fallback).

```
pasteroll brain status             # inspect state, active handoff, and caps
pasteroll brain on                 # enable local MCP (grants zero clips by itself)
pasteroll brain clear-handoff      # clear active shared handoff (leaves history intact)
pasteroll brain off                # disable MCP and clear active handoff
pasteroll mcp-config               # print exact STDIO entries (Codex, Claude Code, OpenCode, ChatGPT desktop)
pasteroll mcp-schema               # print live JSON tool schemas from the server
```

On Windows, **Settings → Agent access** manages the master switch, active handoff summary/clear,
separate OCR/picture/path/app/secret toggles, request limits, copyable client setup instructions, and
an optional hotkey for **Tray → Search shared items…** (a normal focusable, accessible window listing
only authorized shared items for workflows where injected input cannot drive low-level carousel hooks).

Privacy: Pasteroll makes no network connection for MCP. Once a connected client reads a shared item,
that client may send it to its model provider just as if you had pasted it into chat. Local secret
protection withholds likely credentials by default, but detection is imperfect and screenshots may
still show secrets even when OCR misses them. Revocation stops future reads and cannot recall results
already returned to a client. See [PRIVACY.md](PRIVACY.md) and <https://pasteroll.com/agents/>.

## Your data and recovery

### Portable mode

Create an empty `portable.txt` beside the executable. All application data then lives in a `data`
folder beside it, regardless of the working directory. The folder must be writable. Portable mode
does not offer installation or autostart, and rejects `--db` overrides. To remove a portable copy,
quit it and delete its folder; the `uninstall` command is disabled.

On Windows the key is still protected by DPAPI for the signed-in account. Copying a portable folder
to another PC or account does **not** make its history readable there: use `key-export` and
`key-import` to transfer the key securely. Encryption is unchanged.

`pasteroll stop` asks the running copy to quit gracefully and succeeds if none is running. On Linux
it addresses the selected data folder (`--db FILE` outside portable mode); older running versions
without the control pipe must be quit from the tray. On Windows it addresses the current session's
instance. A copy installed by Setup is upgraded using Setup and removed through Settings > Apps.

### Installed data

History is a SQLite database encrypted per clip, in `%LOCALAPPDATA%\Pasteroll` (Windows) or
`~/.local/share/pasteroll` (Linux). **Make a recovery file** so a reinstall or a lost key file
cannot lose the history:

```
pasteroll key-export --out recovery.key     # protected by a passphrase you choose
pasteroll key-import --in recovery.key
```

Read the honest limits in [SECURITY.md](SECURITY.md).

## Verify your download

Each release has a `SHA256SUMS` file.

```powershell
# Windows
Get-FileHash .\pasteroll-0.1.0-beta.28-windows-x64-setup.exe -Algorithm SHA256
```
```sh
# Linux
sha256sum -c SHA256SUMS --ignore-missing
```

The value must match the line in `SHA256SUMS` exactly.

## Build from source

You need a recent stable [Rust](https://rustup.rs) and the platform's build toolchain (MSVC build
tools on Windows). Packaging additionally needs Inno Setup 6 on Windows and Python 3.11+ for the
release tools; Linux packages also need `musl-tools`, binutils and `dpkg-deb`.

```sh
git clone https://github.com/qpd-v/pasteroll
cd pasteroll
cargo build --release -p pasteroll-win      # Windows: target\release\pasteroll.exe
cargo build --release -p pasteroll-linux    # Linux: target/release/pasteroll
cargo clean -p pasteroll-win --profile dev    # removes a possibly stale same-name test binary
cargo test --workspace --exclude pasteroll-linux  # Windows native suite
cargo test --workspace --exclude pasteroll-win   # Linux
```

Release packages: `scripts/package-windows-installer.ps1` builds the setup EXE and portable ZIP;
`scripts/package-linux.sh` builds the static musl archive and `.deb` (the musl Rust target must be
installed beforehand). See [RELEASING.md](RELEASING.md) for tests, private-string scans, checksums
and the manual publication command. No packaging script downloads prerequisites.

The code is split into `pasteroll-core` (storage, crypto, settings), `pasteroll-render` (drawing),
`pasteroll-app` (the controller that is the same on every platform) and one thin crate per
platform (`pasteroll-win`, `pasteroll-linux`).

## Known limits

- Linux: X11 only. Wayland has no global input grabs for ordinary programs.
- Pasting into a program running as administrator (Windows) is blocked by Windows.
- The carousel is not excluded from screen capture (Windows Recall, screen sharing can see it).
- Not Authenticode-signed (Windows). Updates can be installed from the tray menu (optional update
  check, then **Download and install**; see PRIVACY.md and SECURITY.md), or by downloading Setup yourself.
- No macOS build.

## License

Dual-licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. The name "Pasteroll" and its logo are not covered by these licenses; please do not present
a modified build as the official one.


### Image batches and editor navigation

**Image OCR** scans new image clips locally. Type a word from a screenshot into the
carousel search box to find the image. Open the image viewer menu and choose
**Recognized text** to read or copy it. Use Settings to turn off the feature or to start,
cancel, or clear a scan of existing image history. Upgrading does not start a history scan.
On Linux, install Tesseract and the language data needed for your images.

Select a saved **Batch** in the carousel and click the destination to paste its text and
attachments together. New image batches keep the full images in encrypted history, so they
still paste if the original image clips expire. Batches from the earlier preview paste the
thumbnail images they saved. File attachments use the original files on disk.

After sending a Multi-paste, right-click any clip and choose **Replay last batch** to send it to
the current destination, or **Edit last batch…** to inspect, reorder, remove, or replace clips.
To update a prompt, copy the new text, open the editor, select the old text clip, and choose
**Replace**. Pasteroll remembers one batch until you clear history or quit. If an original clip
or file is gone, the editor asks you to fix the batch before sending it.

**Automatic Multi-paste** sends text and attachments separately to chat composers.
Ctrl+E opens optional modes for individual pastes. A receiving app may accept only
some content. If an attachment appears to be missing, check the draft before using
**Retry attachments only** to avoid uploading it twice.

Turn on **Multi-paste** to select several image clips, then press Enter or click the destination.
Text, images, and file clips can be selected together. Press Ctrl+E for batch options:

- **Chat:** pastes text first, then attaches images and files with a second paste. Nothing sends the message.
- **Inline:** offers ordered text and images as HTML for document editors, with plain-text/file alternatives on Windows and X11.
- **Files:** attaches the selected images and files without the text clips.
- **Paths:** saves clipboard images to the image folder from Settings (Desktop by default), then pastes image/file paths without the text clips.

Codex and ChatGPT desktop default to Chat mode. Other apps use Inline for mixed content or Files for
attachment-only selections. The chosen mode is saved per executable in `paste_modes.txt` beside
`config.toml`; for browser chat sites, choose Chat explicitly (the setting applies to that browser,
not an individual website). The destination still decides what it accepts. Ctrl+C copies one
clipboard payload; it cannot perform the two Chat paste steps for another application.

Chat paste checks the destination and clipboard between steps, waits briefly without holding global
input capture, and stops if either changes. After an interrupted sequence, reopen the carousel in
the original destination and right-click a clip → **Retry attachments only** within one minute.
Check the composer before retrying: sending a paste keystroke does not confirm that an attachment
was accepted. Chat mode on GNOME requires the updated companion; older versions fail before the
first paste. Live Codex/browser acceptance must be checked manually.

Attachment batches support up to 32 clips and 24 MB of stored image data. Selected files must still
exist and be regular files. Generated PNG attachments are held privately in `paste-cache`
under the app data folder; batches older than seven days are removed when preparing another batch.
Recipients may accept only some clipboard formats.

Advanced Image Paste has a centered icon toolbar for zoom out, zoom in, Fit and Actual size,
with a separate read-only percentage display. The mouse wheel zooms over the image.
Several selected images open in tabs, with Page Up/Down or click to switch; Paste Paths saves every edited
image to the chosen folder and pastes the paths. Ctrl+wheel zooms around the pointer;
the wheel pans over the preview and scrolls over the settings panel. Drag to pan the normal preview;
Alt+drag pans while cropping or drawing. + and - zoom, 0 fits and 1 shows actual pixels when not typing.
Zoom changes the view only.

Double-click a clip title or blank space beneath its content to paste. Double-click text selects
a word; keep the button down and drag to extend the selection by words.

Manual feature checks: [IMAGE_FEATURES_TESTING.md](IMAGE_FEATURES_TESTING.md).
