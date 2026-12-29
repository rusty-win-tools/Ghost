![Rusty Ghost](docs/images/banner.svg)

# Rusty Ghost

[Download Ghost for Windows](https://github.com/rusty-win-tools/Ghost/releases/latest)

Ghost records a sequence of **manual left clicks**, not a video or an input macro. Send the small `.ghost` file to someone who has the same app. A translucent pointer guides them through the steps. The marker and status badge do not take focus or intercept clicks.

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

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+F10` | Stop recording or playback globally |
| `Ctrl+Shift+F11` | Skip the current step globally during playback |
| `Esc` | Stop while Ghost has focus; dismiss a confirmation |
| `Ctrl+N` / `Ctrl+O` / `Ctrl+S` | New / open / save as |
| `Ctrl+R` / `F5` | Review recording / playback consent |
| `Ctrl+Up` / `Ctrl+Down` | Move the selected step |
| `Ctrl+D` / `Ctrl+Delete` | Duplicate / confirm deletion |
| `Ctrl+B` | Toggle the navigation rail |

## Privacy and limits

- The mouse observer and global shortcuts exist only during a session started with your confirmation. If a required shortcut or the overlay is unavailable the session stops. Ghost does not capture screens, typing, clipboard data, window titles or text field values. No remote connection, app launching, scripting or synthetic input.
- A `.ghost` file is **unencrypted UTF-8 JSON**: version 1, title, and an ordered list of click targets. Targets contain app and window class names, client-relative coordinates in millionths, optional control type/ID/label/bounds and your own prompt. Unknown fields, unsupported versions, invalid target data and files over 1 MiB are rejected. There are no executable steps.
- Ghost excludes its own windows, the desktop and taskbar classes. Recognized password targets are ignored. Short filtered labels for buttons, checkboxes, radio buttons and menu items are optional and off by default; field values are never requested. Applications control their accessibility metadata. Even a control ID, label, prompt or position could identify private content. Avoid sensitive workflows and inspect guides before sharing. Ghost stores shell appearance preferences and a session lock under local application data.
- Use ordinary foreground applications on the same interactive Windows desktop. Title bars, non-client areas, typing, right clicks, scrolling and drag actions are not steps. Very fast, transient or elevated controls, games, secure desktops and custom surfaces may not be accessible. Allow the next marker to appear before each click. Windows with changing classes, localized labels, duplicated IDs or different layouts may need re-recording.

## Build

Windows 10/11 x64 or ARM64, stable Rust with the matching MSVC target, Visual Studio C++ build tools and the Windows SDK are required. Ghost uses the vendored `pulse_ui`/eframe shell, Windows UI Automation and Win32 APIs, `rfd` for file dialogs and Serde for the data format.

Run `.\release.ps1` locally. For development use `cargo run`, `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`. Tests use simulated clicks, geometry and guide data, not a desktop recording.
