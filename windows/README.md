# Toolshed for Windows

The Windows 11 build of Toolshed: the same 120 tools behind the same "I need to…" search, plus **Workspaces** (PDF, Video, Audio) and **Recipes**, written in Rust, in a window that looks and behaves like Windows Settings. Everything runs on this PC. The Mac app in the rest of this repo doesn't depend on anything in this folder.

## Build and run

From this folder (`windows/`):

```powershell
.\build.ps1 -Install
```

`-Install` makes a release build and installs it for the current user, without administrator rights:

- the app goes in `%LOCALAPPDATA%\Programs\Toolshed`, with a Start menu shortcut
- the `toolshed` command goes in its `bin` folder, which is added to your user `PATH` (unless `commandOff` is `true` in `%APPDATA%\Toolshed\settings.json`)

For a distributable per-user GUI installer (`Toolshed_2.0.0_x64-setup.exe`), updater signature and `latest.json`, run:

```powershell
powershell -ExecutionPolicy Bypass -File .\support\package.ps1 -Notes "Toolshed 2.0.0 for Windows 11"
```

FFmpeg is **not** bundled in the installer (keeping the installer to about 30 MB and free of GPLv3 bundling). Instead, Toolshed downloads the pinned gyan.dev 9.1 build (SHA-256 checked) into `%APPDATA%\Toolshed\bin` when you click **Download** in Welcome/Setup or run `toolshed get ffmpeg`.

`.\build.ps1 -Uninstall` removes a `-Install` copy along with the registry entries the app makes for itself (`toolshed://` links, launch at sign-in, the File Explorer menu). Settings and downloaded models stay in `%APPDATA%\Toolshed`.

While iterating, `.\build.ps1` makes a debug build (seconds after a small edit) and `.\build.ps1 debug -Open` also starts it. A release build recompiles the whole app and takes several minutes. `-Features media,pdf` builds only some tool groups (`media`, `capture`, `images`, `pdf`, `ocr`, `docs`, `text`, `dev`, `files`, `system`); the other tools then show as "Not on Windows yet".

If PowerShell answers that running scripts is disabled on this system, run the script as `powershell -ExecutionPolicy Bypass -File .\build.ps1 -Install`.

You need Rust with the MSVC toolchain. The window uses WebView2, which is part of Windows 11. Release builds statically link the Visual C++ runtime so both `Toolshed.exe` and `toolshed.exe` depend only on DLLs that ship with Windows.

Checks:

```powershell
cargo run -p toolshed-core --bin searchcheck    # search quality, the same cases as the Mac app
cargo test -p toolshed-tools-pdf                # one tool group's tests
```

## Layout

| Folder | What it holds |
|---|---|
| `app/` | The window: a Tauri 2 shell (Rust and WebView2), the tray icon, links and File Explorer integration. |
| `app/ui/` | The page, in plain HTML, CSS and ES modules. There is no Node or bundler; the files are compiled into the program, so rebuild after editing them. |
| `app/ui/tools/` | Most tools use one of two standard pages: files in and files out, or text in and text out. The pages for tools that need more than that are here. |
| `crates/core` | The catalog and the search. It reads the `Catalog/*.json` files the Mac app uses, at the repo root, then applies the Windows wording in this folder's `catalog/overrides/` and adds `catalog/windows.json`. |
| `crates/kit` | What a tool is made of: its options, progress reporting, cancellation, and the lookup of helper programs. |
| `crates/tools-*` | The tools, one crate per group. All the work is in Rust. |
| `crates/recipes` | The Recipes engine and folder watcher (all 58 Mac step kinds). |
| `crates/registry` | Every tool in one list, for the app, the command line and the MCP server. |
| `crates/cli` | The `toolshed` command and the MCP server. |
| `support/` | Scripts: packaging (`package.ps1`), smoke testing (`smoke-test.ps1`), third-party notices (`gen-notices.py`), icon generation, the screenshot harness and the start-up benchmark. |

## Design

The look follows Microsoft's guidance for Windows apps: the [design guidelines overview](https://learn.microsoft.com/en-us/windows/apps/design/guidelines-overview) and the [Windows 11 design principles](https://learn.microsoft.com/en-us/windows/apps/design/design-principles). The model for the layout is Windows Settings. The five principles, and what each one means here:

- **Effortless.** The search box takes a description of the job ("make this video smaller"). A file dropped on the window lists the tools that fit it. Each page has one accent button for its main action, which Ctrl+Enter also runs; Esc cancels a running job.
- **Calm.** The window is Mica. Acrylic is used only for surfaces that come and go: menus, search suggestions and toasts. Motion is short and has no bounce, and it is switched off when Windows is set to reduce animations.
- **Personal.** Colors come from your Windows accent and your light or dark setting, and contrast themes are honored. Pinned tools and recipes appear on the home page (pinned recipes also appear in the navigation pane's Pinned section), and each tool remembers its options.
- **Familiar.** A navigation pane on the left (collapsing behind a hamburger button below 800 px, down to 500×400), a breadcrumb title, one setting per card, sentence case, Segoe UI Variable and Fluent icons, as in Settings. The title bar has the standard minimize, maximize and close buttons.
- **Complete and coherent.** Every tool is built from the same page pieces. The app uses the Windows counterparts of what the Mac app plugs into: the Recycle Bin, File Explorer, the notification area and taskbar progress.

The exact materials, corner sizes, type ramp, spacing and timing curves are listed at the top of `app/ui/app.css`.

## Ways in

- **Search from anywhere:** Ctrl+Shift+Space opens Toolshed with the search ready. Turn it on in Setup, the last item in the navigation pane.
- **Links:** `toolshed://tool/<id>`, `toolshed://search?q=<text>` and `toolshed://category/<name>`, the same as on the Mac. `Toolshed.exe toolshed://tool/<id> a.png b.png` opens that tool with those files.
- **File Explorer:** "Open in Toolshed" on the right-click menu of files and folders (under "Show more options"), and in Send to. Toolshed then lists the tools that fit those files. Turn it on in Setup.
- **Notification area:** clipboard history, Keep awake and recent tools. The app keeps running there when the window is closed, unless you turn that off in Setup.
- **Launch at sign-in:** in Setup. The app starts in the notification area, so the window opens without a start-up wait.
- **Command line and AI agents:** below.

Ctrl+Z moves the files the last tool run saved to the Recycle Bin. The files you gave the tool are left alone.

## Command line and MCP

The `toolshed` command has the Mac's 16 actions with the same options, and two general commands:

```powershell
toolshed compress-video clip.mp4 --target-mb 10
toolshed merge-pdfs a.pdf b.pdf
toolshed tools "make pdf smaller"          # search the catalog
toolshed run rotate-images --help          # any file or text tool, with its own options
```

`toolshed --mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server over stdio. It offers the 16 actions plus `describe_tool` and `run_tool`. For Claude Code, after `-Install`:

```powershell
claude mcp add --scope user toolshed -- "$env:LOCALAPPDATA\Programs\Toolshed\bin\toolshed.exe" --mcp
```

`run_tool` refuses tools that move or change the files they are given, and tools that only work from their own page in the window, such as Organize PDF.

## Differences from the Mac app

Tool names are shown in sentence case ("Compress video"), as Windows does. The Mac app's "Mac" category of system tools is a "Windows" category here.

What stands in for the Apple-only pieces:

| On the Mac | On Windows |
|---|---|
| Spotlight actions, App Shortcuts, Shortcuts | Ctrl+Shift+Space, `toolshed://` links, the `toolshed` command |
| Raycast extension | None. Launchers that can open a link can use `toolshed://`. |
| Share menu, Finder Quick Actions, Open With | "Open in Toolshed" in File Explorer and Send to. It is one entry that lists the matching tools, not an entry per tool. |
| Control Center controls, widget, menu bar | The notification-area menu |
| Vision text recognition | PaddleOCR models, run locally |
| Vision background removal and face detection | U²-Net or IS-Net for backgrounds, YuNet for faces |
| Speech recognition | Whisper (through FFmpeg), or Windows dictation |
| Apple translation | OPUS-MT models, with M2M100 for pairs OPUS-MT lacks. Quality is lower for some language pairs. |
| System voices | Windows voices and Piper neural voices. The Windows "natural" Narrator voices can't be used by other apps. |
| ScreenCaptureKit | Windows Graphics Capture. Recordings are `.mp4`, and system sound and the microphone are mixed into one track. |
| Continuity Camera scanning | A scanner, or photos of the pages with the corners found for you |
| WebKit (Web page to PDF, Markdown to PDF) | Microsoft Edge, headless. Page breaks fall differently. |
| Ghostscript for Compress PDF | A built-in compressor that needs no other program. Ghostscript is offered as an option when it is installed. |
| Homebrew packages | winget packages. FFmpeg is downloaded on first use into `%APPDATA%\Toolshed\bin`. |
| Trash, quarantine flag, login items, `tccutil`, `networkQuality` | Recycle Bin, Mark of the Web, startup apps (Run keys, Startup folders, tasks, services), Windows consent records, a speed test against Cloudflare |

Smaller differences:

- The built-in PDF compressor recompresses pictures but leaves fonts alone. A test PDF carrying a whole font came out at 54% of its size, against 9% with Ghostscript.
- HEIC photos need the HEIF and HEVC extensions from the Microsoft Store.
- The *Uninstall app* tool runs a program's own uninstaller and then moves what it leaves behind to the Recycle Bin. Removing a program this way can't be undone.
- *Hidden settings* has Explorer, taskbar and Start menu switches in place of the Finder and Dock ones.
- *Clean keyboard* can't block Ctrl+Alt+Del. *Keep awake* doesn't stop a laptop sleeping when its lid is closed.
- The color and coordinate pickers cover only the screen the pointer is on.
- Leaving the *Download video* or *Transcribe* page cancels the job that is running.
- Several archives extracted together go into one "Extracted" folder. The Mac app gives each its own.
- The maximize button doesn't show the Snap layouts flyout when you hover over it, because the page draws its own title bar.

## Speed

`support\bench.ps1` starts the release build ten times and reports how long after the process is created the first page is on screen. On the development PC (Toolshed 2.0.0 release build), the first run took 468 ms and the other nine had a median of 591 ms (504 to 628 ms). Each run starts WebView2 from nothing. With Launch at sign-in on, the app is already running and only the window has to open.

There is no Mac figure to set beside these yet.

## Other people's software

- **FFmpeg** is downloaded on first use into `%APPDATA%\Toolshed\bin` (not bundled in the installer): the pinned 9.1 "full shared" Windows build from [gyan.dev](https://www.gyan.dev/ffmpeg/builds/), SHA-256 checked. That build is licensed under GPLv3; downloading it directly from the builder's release keeps it out of the Toolshed installer. Toolshed runs it as a separate program.
- **Models** are downloaded the first time a tool needs them and kept under `%APPDATA%\Toolshed`, with SHA-256 pins verified against `packs.json` and `notices-extra.json`: PaddleOCR (Apache-2.0), IS-Net for Remove background (Apache-2.0 code; trained on DIS5K — see notes before commercial redistribution), Whisper (MIT), OPUS-MT (Apache-2.0, about 120 MB per direction), M2M100 (MIT, about 640 MB) and 13 Piper neural voices (all pinned to `rhasspy/piper-voices` revision `8d2c956a`). The small U²-Net model (Apache-2.0) and YuNet (MIT) are part of the app. ONNX Runtime (MIT) is downloaded once, with the first translation model.
- **Optional programs**, installed from Setup with winget: yt-dlp and Deno for Download video, LibreOffice for the Office conversions, 7-Zip for rar, 7z and iso archives.
- **Icons** are Microsoft's Fluent UI System Icons (MIT), copied into `app/ui/icons.js` by `support\gen-icons.py`.
- **Full notices** are generated into `THIRD-PARTY-NOTICES.txt` by `support\gen-notices.py`.

## Working on the pages

`support\shot.ps1` starts the debug build, opens the link you give it, waits, and saves a picture of the window:

```powershell
support\shot.ps1 -Out shot.png -Link toolshed://tool/compress-video -Files clip.mp4 -Quiet -Theme light
```

`-Quiet` opens the window behind everything else without taking the keyboard. `-Script file.js` runs JavaScript in the page after it loads, to click through a flow. Page errors are printed when the run ends. Runs keep their settings in `%TEMP%\toolshed-dev-data`, or the folder given by `-Data`, so your real settings aren't touched.
