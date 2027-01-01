# Toolshed

A personal, offline Mac toolbox: 120 tools behind one "I need to…" search bar. Everything runs on this Mac. Toolshed uploads nothing and uses no AI itself.

![Toolshed home screen with the search bar, workspaces, recipes and Quick Start](docs/images/home.png)

## Install

There is no ready-made download yet, so you build the app on your own Mac. You type one line, and your Mac does the rest.

**You need** a Mac with Apple silicon (an M-series chip) running macOS 26 or later. To check, open the Apple menu → About This Mac.

1. **Install Xcode**, Apple's free app-building tool, from the App Store. It is a large download. Open it once and accept the license, then you can quit it.
2. **Open Terminal.** Press ⌘Space, type `Terminal` and press Return.
3. **Copy the line below**, paste it into Terminal and press Return:

   ```bash
   git clone https://github.com/yypark120/toolshed.git && cd toolshed && ./build.sh release --install
   ```

   This downloads Toolshed into a `toolshed` folder, builds it and puts it in your Applications folder. It can take a few minutes. It has worked when you see `Installed to /Applications/Toolshed.app` and Toolshed opens.

   To update Toolshed later, or to try again after it stops partway, run this instead, because the `toolshed` folder already exists:

   ```bash
   cd ~/toolshed && git pull && ./build.sh release --install
   ```

   If it still fails, email the address under [Credits](#credits).

**Optional: Spotlight actions.** Spotlight is the search box you opened with ⌘Space (⌘ is the Command key). For it to run Toolshed's tools directly, Apple requires the app to be signed with a certificate, which is free with your Apple ID:

1. Open Xcode again. In the menu bar, choose Xcode → Settings → Accounts and sign in with your Apple ID.
2. Select your account, click Manage Certificates, then **+** → Apple Development.
3. In Terminal, run `cd ~/toolshed && ./build.sh release --install` again.

**For developers:** to run the app from `build/` without installing it, use `--open` in place of `--install`. Without Xcode, the build falls back to the Command Line Tools.

The first launch shows what to try first:

![Welcome sheet: say what you need, drop files, chain tools into recipes, pin favorites](docs/images/welcome.png)

## Windows 11

Toolshed 2.0.0 is also available for **Windows 11 (x64)** as a Rust build with a Windows Settings-style interface (Mica/acrylic, Segoe UI Variable, Fluent icons). It includes the same 120 tools, **Workspaces** (PDF, Video, Audio), **Recipes** (all 58 step kinds and folder watching), the `toolshed` CLI, and the MCP server.

- **Download:** grab `Toolshed_2.0.0_x64-setup.exe` (~30 MB) from the [Toolshed 2.0.0 for Windows release](https://github.com/yypark120/toolshed/releases/tag/windows-v2.0.0). It installs per-user with no admin rights required.
- **Unsigned installer:** Windows SmartScreen will show a warning on first run ("More info" → "Run anyway") until the installer is code-signed.
- **FFmpeg on first use:** to keep the installer small and avoid bundling GPLv3 binaries, Toolshed downloads FFmpeg (pinned gyan.dev 9.1, SHA-256 verified) into `%APPDATA%\Toolshed\bin` when you click **Download** in Welcome/Setup or run `toolshed get ffmpeg`.
- **Build from source:** see [windows/README.md](windows/README.md).

![Toolshed for Windows home screen in dark mode with Workspaces, Recipes and Quick start](docs/images/windows/home.png)

![Toolshed for Windows home screen in light mode](docs/images/windows/home-light.png)

![Searching "make this pdf smaller" on Windows lists Compress PDF first](docs/images/windows/search.png)

![Compress PDF on Windows using the built-in compressor](docs/images/windows/compress-pdf.png)

### Key differences: macOS vs Windows

| Area | macOS (primary) | Windows 11 |
|---|---|---|
| Stack & UI | Native Swift/SwiftUI, Liquid Glass | Rust + Tauri 2 (WebView2), Windows Settings look (Mica, acrylic) |
| Search & launchers | Spotlight actions, App Shortcuts, Raycast extension, Shortcuts | `Ctrl+Shift+Space` global search, `toolshed://` links, `toolshed` CLI |
| System integration | Share menu, Finder Quick Actions, Control Center & widget, menu bar | File Explorer "Open in Toolshed" & Send to, notification-area tray icon |
| OCR, backgrounds, faces | Apple Vision | Local ONNX models (PaddleOCR, IS-Net, YuNet) |
| Speech & translation | Apple Speech, system voices, Apple Translation | Whisper (via FFmpeg), Windows voices + 13 Piper neural voices, OPUS-MT / M2M100 |
| Screen recording | ScreenCaptureKit | Windows Graphics Capture (`.mp4`, mixed audio track) |
| Compress PDF | Ghostscript | Built-in Rust compressor (Ghostscript optional when installed) |
| Web / Markdown to PDF | WebKit | Headless Microsoft Edge |
| Packages & tools | Homebrew (`brew install`) | `winget` (yt-dlp, Deno, LibreOffice, 7-Zip); FFmpeg downloaded on first use |
| System category | "Mac" (Trash, quarantine, login items, `tccutil`) | "Windows" (Recycle Bin, Mark of the Web, startup apps, Explorer/taskbar settings) |

For the full list of minor platform differences, see [windows/README.md](windows/README.md#differences-from-the-mac-app).

## Using Toolshed

Type what you need in plain words. Press Return to open the top match, or ⌘K to search from anywhere in the app.

![Searching "make this pdf smaller" lists Compress PDF first](docs/images/search.png)

Add files, set the options and press the main button. Results are saved next to the originals, or in the default folder you choose in Setup (in the sidebar, or ⌘,). Click a result to compare it with the original, or drag it out.

![Compress Images showing the original and the result side by side, with the size of each file](docs/images/before-after.png)

Some tools preview the output before you run them. Stitch Images redraws the layout as you reorder files or change the options:

![Stitch Images previewing three pictures joined top to bottom](docs/images/stitch-preview.png)

Long jobs show progress and can be cancelled, and each tool remembers its last settings. Media tools show a Before & after preview (video and audio play, GIFs animate, PDFs and folders show thumbnails). Blur Faces previews live, with soft-edged ovals over the faces.

| Key or gesture | What it does |
|---|---|
| ⌘O | Choose files |
| ⌘Return | Run the main action (except actions that delete or rewrite files) |
| Space | Quick Look the result |
| ⌘Z (on a tool page) | Move the files the last run saved to the Trash. Originals and files changed since the save are left alone. |
| ⌘[ and ⌘], or a two-finger swipe | Go back and forward. The swipe follows the “Swipe between pages” trackpad setting. |

Setup has an accent color setting: the Mac’s own, one of the System Settings colors, or any color from the color wheel.

## Workspaces

The PDF, Video and Audio cards on the home screen open one file for several edits in a row. The Workspaces page in the sidebar shows all three and the tools each one offers. Inside a workspace, a tool strip across the top lists the tools that take that kind of file. Pick one, apply it with its button, then pick the next. Something of another kind, such as frames, a GIF or a transcript, is saved next to the original, or to your default save folder, and leaves the file you are editing as it was. Edits are made on a temporary copy. In a workspace, ⌘Z and ⇧⌘Z undo and redo edits. Save (⌘S) writes the result as “name edited” next to the original, or to your default save folder.

![PDF workspace with the tool strip above the page list](docs/images/workspace-pdf.png)

![Audio workspace with a waveform and the trim controls](docs/images/workspace-audio.png)

## Recipes

A recipe runs several file tools in a row, such as resize, convert, then zip. To make one, press New Recipe on the home screen or under Recipes in the sidebar. Give it a name and, if you like, a description, then click tools or drag them into the list in the order they should run. Any tool that works from files and a few settings can be a step, such as trimming a video, watermarking a PDF or leveling audio. Tools you work by hand (crop a PDF page by eye, sign, redact), tools that only report something, and the password tools are not steps. The editor has a search box and suggests steps that fit what the recipe makes so far. Press Run on the finished recipe, or drop files onto it. Steps work on temporary copies, so only the final results are saved, next to the originals.

![Recipe editor with three steps on the left and the tool list on the right](docs/images/recipe-editor.png)

The Recipes page starts with an example that resizes and converts photos, removes their metadata and zips them. Recipes are listed on the home screen and can be pinned to Quick Start.

A recipe can also watch a folder: tick Watch a folder in the editor. While Toolshed is open, files added to that folder run through the recipe and the results go in a `Processed` folder inside it. Files already there, or added while Toolshed was closed, are left alone.

## Ways in

- **Spotlight:** every tool is a Spotlight *action* (an App Intent generated from the catalog by `Support/gen-intents.py`), which Spotlight lists above files. Tools are also indexed as content with their search phrases, and each use boosts that tool's ranking. The 10 most common tools are App Shortcuts ("Compress Video with Toolshed").
- **Raycast:** an extension in `Raycast/` adds every tool as a Raycast command, with its catalog phrases as keywords, so "compress video" or "pdf to jpg" finds it from Raycast's main search. It also adds Browse Toolshed Tools (every tool by category) and Search Toolshed, which hands a query to Toolshed's own search. See [Raycast setup](#raycast-setup).
- **Links:** `toolshed://tool/<id>` opens a tool (ids are in `Catalog/*.json`), `toolshed://search?q=<text>` opens the search with that text typed, and `toolshed://category/<name>` opens a category. Any launcher or script that can open a URL can use these.
- **Shortcuts:** file actions take files and return files, so they chain and work as Quick Actions: compress, convert and resize images, remove metadata or backgrounds, merge, split, extract, compress and OCR PDFs, compress video, extract audio, zip and unzip. Results are saved next to the originals unless "Save Next to Originals" is off.
- **Open With and the Dock:** open files with Toolshed, or drop them on its Dock icon, to see the tools that fit them. It never becomes a default app.
- **Share menu:** send files, images or a web link (to Web Page to PDF) from other apps. Image data with no file behind it is saved to Downloads first. If Toolshed isn't listed, turn it on in System Settings → General → Login Items & Extensions → Sharing.
- **Control Center and widgets:** controls for Keep Awake, Record Screen and the last tool you used, and a Toolshed widget with recent tools. Pressing one brings Toolshed forward.
- **Finder:** right-click files → Quick Actions/Services → "Compress with Toolshed", "Remove Background with Toolshed", "Open in Toolshed" and more (declared under `NSServices` in `Support/Info.plist`).
- **AI agents (MCP) and terminal:** `Toolshed --mcp` lets an agent run file tools itself, and the `toolshed` command runs them from a shell; see [MCP setup](#mcp-setup) and [Command line](#command-line).
- **Menu bar:** clipboard history, Keep Awake, recent tools. The app keeps running there when the window is closed.
- **Setup** (sidebar or ⌘,): launch at login, menu bar icon, Homebrew packages, permissions, Spotlight reindex.

**Spotlight tips:** assign *quick keys* to the Toolshed actions you use most (Spotlight shows "Add quick keys" next to a result) to pin them to the top, and turn on *Launch at login* in Setup so actions don't have to start the app.

### Raycast setup

You need [Raycast](https://www.raycast.com) and Node.js (`brew install node`). Nothing is published to the Raycast Store; the extension runs as a local development extension.

1. Install Toolshed with `./build.sh release --install`. This also registers the `toolshed://` links the extension uses.
2. Add the extension to Raycast:

   ```bash
   cd Raycast
   npm install
   npm run dev
   ```

   Raycast opens and adds the Toolshed extension. When the terminal prints `ready - built extension successfully`, press Ctrl-C. The extension stays installed.
3. Optional: in Raycast, run "Manage Fallback Commands" and add Search Toolshed. Then any search Raycast can't match offers to send it to Toolshed.

After that, `./build.sh` regenerates the extension from the catalog and rebuilds it into Raycast, so new tools and phrases show up there without repeating these steps. The tool commands are generated by `Support/gen-raycast.py`.

### MCP setup

The app binary is also a [Model Context Protocol](https://modelcontextprotocol.io) server over stdio. For Claude Code:

```bash
claude mcp add --scope user toolshed -- /Applications/Toolshed.app/Contents/MacOS/Toolshed --mcp
```

![Setup switches for the toolshed command and AI agents, with buttons that copy the connect commands](docs/images/setup-agents.png)

Other MCP clients take the same command with the `--mcp` argument. Setup in the app has buttons that copy these commands, and a switch that stops connected agents from running anything.

An agent can convert, compress, resize and clean images, remove backgrounds, merge, split, compress and OCR PDFs, extract pages, compress video, extract audio, zip and unzip. It can also search all the tools and open one in the app for you. The file tools write new files next to the originals and never overwrite or delete.

The work happens on this Mac, but the agent sees the paths you give it and the results it gets back, and an agent that runs in the cloud sends those to its provider.

### Command line

`./build.sh release --install` also installs a `toolshed` command in `/opt/homebrew/bin` or `/usr/local/bin`, or prints the `sudo` command to run if neither is writable. You can also install or remove it with the switch in Setup. It does what the MCP server does, for you or an agent in a terminal:

```bash
toolshed --help
toolshed compress-image --quality 0.6 --max-side 2000 photo.jpg "other photo.png"
toolshed merge-pdfs a.pdf b.pdf
toolshed compress-video --help
```

File tools write new files next to the originals. Results go to stdout and errors to stderr, and the exit status is nonzero if any file failed. Put `--` before a file name that starts with a dash.

## Layout

| Path | What it is |
|---|---|
| `Catalog/*.json` | The tool list and phrase database, one file per category. Edit these to improve search. |
| `Raycast/` | The Raycast extension. `package.json` tool commands, `src/open-*.ts` and `assets/tools.json` are generated from the catalog. |
| `Catalog/synonyms.json` | Word and phrase synonyms applied to both queries and phrases ("shrink" → compress, "pic" → image). |
| `Sources/ToolshedCore` | Catalog loader and the search engine (synonyms, stemming, fuzzy matching, IDF weighting, direction-aware "X to Y"). |
| `Sources/Toolshed/App` | Window, sidebar, home and search UI, tool pages. |
| `Sources/Toolshed/Components` | Shared UI: shared boxes, the drop-files-and-run view, text in/out view. |
| `Sources/Toolshed/Tools` | Tool implementations. `ToolRegistry.swift` maps catalog ids to views. |
| `Sources/searchcheck` | Search regression tests. |

## Improving search

1. Use the app. Searches with no match, or where you picked something other than the top result, are logged to `~/Library/Application Support/Toolshed/search-log.jsonl` (Help → Show Search Log in Finder).
2. Add those phrasings to the right tool's `phrases` in `Catalog/<category>.json`, or a synonym to `synonyms.json`.
3. Check that nothing regressed:

   ```bash
   swift run -c release searchcheck
   ```

   To see how one query scores, pass it as an argument:

   ```bash
   swift run -c release searchcheck "shrink my vid"
   ```

## Testing

- `./check-tools.sh`: headless checks of every tool's core logic (images, PDFs, text, developer tools, files, FFmpeg, Ghostscript, LibreOffice, progress/cancel) plus inputs that once crashed the app. Makes its own sample media.
- `swift run -c release searchcheck`: search-quality regression tests.
- UI self-test: opens every tool page with a matching sample file and logs each one that loads. Put sample files (a video, audio, image, PDF, docx, …) in a folder, then run `open --env TOOLSHED_SELFTEST=/path/to/folder /Applications/Toolshed.app` and read `selftest.log` there. To open one tool with files (handy for screenshots): `open --env TOOLSHED_OPEN="tool-id|/path/a|/path/b" /Applications/Toolshed.app`, plus `--env TOOLSHED_OPEN_RUN=1` to press its button (`TOOLSHED_WINDOW=900x600` and `TOOLSHED_APPEARANCE=dark` set the window up). Add `--env TOOLSHED_SELFTEST_RUN=1` to also press each file tool's main button on the samples and log a `RESULT ✓/✗` line per tool (two videos, two PDFs and two images let the merge tools run). Transcribe, Add Subtitles, Fix "App Is Damaged", Reset Permissions, Uninstall App and Batch Rename are never auto-run.

## Adding a tool implementation

1. Write a SwiftUI view in `Sources/Toolshed/Tools/`. Use `FileBatchView` for file-in/file-out tools and `TextIOView` for text tools.
2. Register it in `ToolRegistry.builders` under its catalog id.

## Dependencies

Most tools use only macOS frameworks. A few call free command-line tools from Homebrew. If one is missing, the tool shows the install command instead of failing.

| Package | Install | Used by |
|---|---|---|
| FFmpeg | `brew install ffmpeg` | Video and audio tools |
| FFmpeg (full build) | `brew install ffmpeg-full` | Optional; preferred by the FFmpeg tools when present |
| yt-dlp | `brew install yt-dlp` | Download Video (`brew upgrade yt-dlp` when sites change) |
| Ghostscript | `brew install ghostscript` | Compress PDF |
| LibreOffice | `brew install --cask libreoffice` | Word/PowerPoint/Excel to PDF, Convert Documents |
| m1ddc | `brew install m1ddc` | Display Control |

## Permissions

macOS asks the first time a tool needs one:

- **Screen Recording:** Record Screen, Capture Text.
- **Microphone:** Record Audio, Record Screen (if the mic is on).
- **Speech Recognition:** Transcribe.
- **Accessibility** (called System & App Protection Override on macOS 27): Clean Keyboard, Mouse Fixes.

## Notes

- **Window and materials:** the system paints the window, so light and dark mode match Apple's apps. Liquid Glass is on the sidebar, toolbar, search field and main buttons, and content boxes have a standard fill. System Settings → Appearance and Reduce Transparency apply as they do elsewhere.
- **Design:** modeled on Apple's own Mac apps. Home has a System Settings-style Quick Start (recent and essential tools in grouped lists) and App Store-style shelves per category. Every tool fills one screen and shows its description as the window subtitle. File and editor tools have an inspector for files, options and the main action, next to a large work area; in a narrow window the inspector becomes an action bar and an options tray. Simple tools use a centred pane like the ones in System Settings. Search is one Spotlight-style glass panel. `Components/ToolLayout.swift` has the page layout and `Components/Design.swift` the type helpers; `App/DesignCards.swift` has the icons, cards and shelves.
- **App icon:** `Support/AppIcon.icon` is an Icon Composer icon (light, dark and tinted, with Liquid Glass), generated by `swift Support/make-icon-composer.swift` and compiled by `build.sh` with Xcode's `actool`. Without Xcode the build falls back to the fixed dark `Support/AppIcon.icns` from `Support/make-icon.swift`.

- **Signing:** `build.sh` signs with your "Apple Development" certificate when one exists (Xcode → Settings → Accounts → Manage Certificates). This is required for Spotlight actions: macOS won't run App Intents from an app without a Team ID ("Unable to get teamId" in `linkd` logs). It also keeps privacy permissions across rebuilds. If the certificate shows as invalid, install Apple's WWDR G3 intermediate from apple.com/certificateauthority. Without a certificate the build falls back to ad-hoc signing.
- **Background helpers:** Clipboard History and mouse scroll reversal run only while Toolshed is open.

## Release notes

See [release-notes](release-notes/README.md) for what each version added.

## Credits

Contact yypark@umich.edu

## License

MIT.
