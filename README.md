<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Ghost: Create and follow interactive Windows walkthroughs"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Ghost</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Ghost/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Ghost/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Ghost/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Ghost/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#make-a-walkthrough">Make a walkthrough</a> &middot; <a href="#shortcuts">Shortcuts</a> &middot; <a href="#privacy-and-limits">Privacy</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Ghost/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Ghost records **manual left clicks**, not a screen recording or input macro. Share a small `.ghost` guide with someone who has the same app, or turn the steps and screenshots you supply into a local demonstration video. The interactive guide's translucent pointer and status badge do not take focus or intercept clicks.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Ghost/releases/latest/download/Ghost-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Ghost/releases/latest/download/Ghost-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Ghost/releases/latest/download/Ghost-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Ghost/releases/latest/download/Ghost-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Ghost** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Ghost.exe`. Keep `rusty-ghost-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Ghost.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Ghost-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Ghost/releases/latest/download/SHA256SUMS.txt) from the same release.

## Make a walkthrough

1. Open the app you want to demonstrate. In Ghost choose **Record** (`Ctrl+R`), review the scope and start recording. Wait for the recording indicator, then use `Alt+Tab` to switch apps.
2. Click the targets. By default the first eligible click selects the process **and is the first step**. Subsequent clicks in other processes are ignored. For a multi-app guide, append a recording for each app or explicitly opt into **Record across foreground apps**.
3. Press `Ctrl+Shift+F10` anywhere, or return to Ghost and choose **Stop**. Each recording appends to the draft. The maximum is 500 steps.
4. Select a step to edit its prompt. Re-record just that target, duplicate, move or delete it using the toolbar or right-click menu. **Use point only** removes the control metadata from this draft and allows editing the X/Y percentages.
5. Review the file's contents for private information. Choose **Save as** (`Ctrl+S`) to write a `.ghost` file. Drafts are in memory until saved.

## Follow a walkthrough

Open (`Ctrl+O`) or drop one `.ghost` file into Ghost and review the steps. Nothing plays on open. Start **Play** (`F5`), then bring the correct window to the front yourself. Click the indicated control or the center of the ring. Unrelated clicks, injected mouse events and drags do not count as completed clicks. The last matching click ends playback. Skipped steps are counted separately.

Ghost matches the active application by executable **basename** and window class, not document title or file path. It drops per-instance suffixes from common WPF and WinForms classes. When available, it locates the live Windows UI Automation control by type and ID or opted-in label. Recorded bounds help distinguish repeated controls. Without a usable identifier, the point is stored relative to the window's client area. Screen positions are recomputed for window movement, resizing and different monitor scales.

If a window or control is missing, hidden or covered, Ghost waits. Switch windows, reveal the control or restore the expected layout. For a missing control, you can explicitly choose **Use saved point** in Ghost for this step only, or skip it. Check what is under the marker before clicking, especially with point-based guides or files from others. A point cannot follow a rearranged control. Ghost cannot distinguish identical windows or verify that a click achieved the intended result.

## Make a demo video

1. Open an existing `.ghost` file or record a draft. Choose **Demo video** in the navigation rail. This editor never opens the target app, starts a mouse observer, moves the real pointer or performs the walkthrough.
2. Select a step and choose **Add images…**, or drop a PNG or JPEG. Use the window's **client area just before the click**, without title bar or borders. Ghost maps the saved X/Y percentages to the entire image, including for control-based steps. Crop, resize or redact the source yourself before import. Review alignment with **Show click**; a different layout can put the marker in the wrong place.
3. To fill consecutive empty steps, choose multiple images together. Files are sorted by file name; use `01.png`, `02.png`, etc. The whole batch must fit. Choose one image to replace a step, **Remove** to detach it, **Use previous image** to reuse the preceding still, or **Fill gaps** to use this image for later empty steps. Reuse makes the camera pan continuously between targets. Different images dissolve into the next overview.
4. Drag or type the **Move** time (0.3–4 s), **Pause** after arrival (0.5–12 s) and **Zoom** (100–300%) per step. The camera eases toward each target, with a visible cursor, halo and click pulse. **Show typed prompts in video** is off by default. It includes your nonblank notes, not automatic control labels or IDs. Otherwise Ghost shows generic instructions. Edit notes in **Walkthrough**.
5. Scrub the timeline, preview from the playhead, or use **From start** (`F5` in this editor). Preview runs at half resolution and may skip frames on slower computers. It stops on missing images. Check each scene, including unzoomed areas and transitions. There is **no automatic redaction**.
6. Attach every step, choose **MP4** or **AVI**, then **Export…** (`Ctrl+E`). Review the confirmation and choose a **new** local file. Encoding runs in the background with progress and cancellation. Both formats are silent, 1280 × 720 at 30 fps. Only the rendered pixels are exported; Ghost does not copy image metadata, the guide, or source file names into the movie.

**Formats and recovery.** MP4 uses the Windows Media Foundation H.264 encoder. If that component is unavailable (for example on Windows N without the Media Feature Pack), select **AVI** and retry. AVI uses a built-in Motion JPEG writer, needs no installed encoder and can be much larger; the classic AVI limit here is 2 GiB. Shorten the video or use MP4 if it exceeds that size. Neither path needs FFmpeg, a network service or an account. Choose a writable, nonsynced folder with sufficient space. Export stages an unencrypted `.<process-id>.pending` sibling, publishes only a completed movie and never replaces an existing file. Cancellation takes effect between frames. An abrupt termination or storage failure can leave a partial staging file; after closing Ghost, check and remove that file if necessary.

**Draft and privacy.** Screenshots and timing are session-only. `Ctrl+S` saves **only** the original interactive `.ghost` format. Moving or duplicating a step carries its image and timing; deleting or re-recording its target clears them. Reopening a guide starts with no images, and no guide can tell Ghost to load an image. Ghost keeps a decoded snapshot of each imported file, so replacing/redacting the source later does not update the draft: explicitly replace the image in Ghost. Each input is limited to 32 MiB, 8192 pixels per side and 16,777,216 pixels total; the draft allows 384 MiB of decoded images. Reused images share memory. Use still images, not animations. Preview the captions: very long text can be clipped and the bundled font has limited script coverage. These are animated stills, not a live simulation of app behavior.

## Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+F10` | Stop recording or playback globally |
| `Ctrl+Shift+F11` | Skip the current step globally during playback |
| `Esc` | Stop while Ghost has focus; dismiss a confirmation |
| `Ctrl+N` / `Ctrl+O` / `Ctrl+S` | New / open / save as |
| `Ctrl+R` / `F5` | Review recording / guided playback consent outside Demo video |
| `Space` / `F5` in Demo video | Toggle local preview / preview from the beginning |
| `Ctrl+E` / `Esc` in Demo video | Review export / pause preview or cancel a job |
| `Ctrl+Up` / `Ctrl+Down` | Move the selected step |
| `Ctrl+D` / `Ctrl+Delete` | Duplicate / confirm deletion |
| `Ctrl+B` | Toggle the navigation rail |

## Privacy and limits

- The mouse observer and global shortcuts exist only during a session started with your confirmation. If a required shortcut or the overlay is unavailable the session stops. Ghost does not capture screens, typing, clipboard data, window titles or text field values. No remote connection, app launching, scripting or synthetic input.
- A `.ghost` file is **unencrypted UTF-8 JSON**: version 1, title, and an ordered list of click targets. Targets contain app and window class names, client-relative coordinates in millionths, optional control type/ID/label/bounds and your own prompt. Unknown fields, unsupported versions, invalid target data and files over 1 MiB are rejected. There are no executable steps.
- Ghost excludes its own windows, the desktop and taskbar classes. Recognized password targets are ignored. Short filtered labels for buttons, checkboxes, radio buttons and menu items are optional and off by default; field values are never requested. Applications control their accessibility metadata. Even a control ID, label, prompt or position could identify private content. Avoid sensitive workflows and inspect guides before sharing. Ghost stores shell appearance preferences and a session lock under local application data.
- Use ordinary foreground applications on the same interactive Windows desktop. Title bars, non-client areas, typing, right clicks, scrolling and drag actions are not steps. Very fast, transient or elevated controls, games, secure desktops and custom surfaces may not be accessible. Allow the next marker to appear before each click. Windows with changing classes, localized labels, duplicated IDs or different layouts may need re-recording.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

From Hub or a shortcut, `Ghost.exe --handoff "C:\Example\input"` routes local
paths through the same import flow at startup. Use supported input types only.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Ghost.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyGhost.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Ghost.exe` in the build output. Keep `rusty-ghost-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Windows 10/11 x64 or ARM64, stable Rust with the matching MSVC target, Visual Studio C++ build tools and the Windows SDK are required. Ghost uses the vendored `pulse_ui`/eframe shell, Windows UI Automation and Win32 APIs, `rfd` for file dialogs and Serde for the data format. The video path uses `image`, `tiny-skia`, `ab_glyph` and the existing egui fonts. Media Foundation is loaded from the Windows system directory only when exporting MP4.

Run `.\release.ps1` locally. For development use `cargo run`, `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`. Tests use simulated clicks and synthetic images, including decoding frames from an exported AVI. On Windows with H.264 encoding available, run `cargo test --locked -- --include-ignored` to also exercise the native MP4 encoder.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
