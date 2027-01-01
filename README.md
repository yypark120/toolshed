# Toolshed

A personal, offline toolbox for **macOS and Windows 11**: 120 tools behind one "I need to…" search bar. Everything runs locally — Toolshed uploads nothing and uses no AI itself.

![Toolshed home screen with the search bar, workspaces, recipes and Quick Start](docs/images/home.png)

## Install

Toolshed ships as parallel releases for **macOS** and **Windows 11**.

### macOS

Requires Apple silicon (M-series) and macOS 26 or later. Install **Xcode** from the App Store, open it once to accept the license, then run in Terminal:

```bash
git clone https://github.com/yypark120/toolshed.git && cd toolshed && ./build.sh release --install
```

To update later (or resume): `cd ~/toolshed && git pull && ./build.sh release --install`. Use `--open` instead of `--install` to run from `build/`.

For **Spotlight actions**, sign in with your Apple ID under *Xcode → Settings → Accounts → Manage Certificates → + → Apple Development*, then re-run `./build.sh release --install`.

### Windows 11

Download **`Toolshed_2.0.0_x64-setup.exe`** (~30 MB) from the [Windows 2.0.0 release](https://github.com/yypark120/toolshed/releases/tag/windows-v2.0.0). It installs per-user with no admin rights required.

- **SmartScreen:** the installer is currently unsigned — click **More info → Run anyway** on first launch.
- **FFmpeg:** downloaded on first use (pinned gyan.dev 9.1, SHA-256 verified) into `%APPDATA%\Toolshed\bin` via Welcome/Setup or `toolshed get ffmpeg`.
- **Build from source:** see [windows/README.md](windows/README.md).

![Toolshed for Windows home screen in dark mode](docs/images/windows/home.png)

![Toolshed for Windows home screen in light mode](docs/images/windows/home-light.png)

![Searching "make this pdf smaller" on Windows lists Compress PDF first](docs/images/windows/search.png)

![Compress PDF on Windows using the built-in compressor](docs/images/windows/compress-pdf.png)

### macOS vs Windows

| Area | macOS | Windows 11 |
|---|---|---|
| Stack & UI | Swift / SwiftUI, Liquid Glass | Rust + Tauri 2 (WebView2), Windows Settings look (Mica, acrylic) |
| Launchers | Spotlight, App Shortcuts, Raycast, Shortcuts | `Ctrl+Shift+Space`, `toolshed://` links, `toolshed` CLI |
| Shell integration | Share menu, Finder Quick Actions, Control Center, menu bar | File Explorer "Open in Toolshed" & Send to, notification-area tray |
| OCR, backgrounds, faces | Apple Vision | Local ONNX models (PaddleOCR, IS-Net, YuNet) |
| Speech & translation | Apple Speech, system voices, Apple Translation | Whisper (via FFmpeg), Windows + 13 Piper neural voices, OPUS-MT / M2M100 |
| Screen recording | ScreenCaptureKit | Windows Graphics Capture (`.mp4`, mixed audio) |
| Compress PDF | Ghostscript | Built-in Rust compressor (Ghostscript optional) |
| HTML / Markdown to PDF | WebKit | Headless Microsoft Edge |
| Optional packages | Homebrew (`brew install`) | `winget` (yt-dlp, Deno, LibreOffice, 7-Zip) |
| System category | "Mac" (Trash, quarantine, login items, `tccutil`) | "Windows" (Recycle Bin, Mark of the Web, startup apps, Explorer/taskbar tweaks) |

Full platform notes are in [windows/README.md](windows/README.md#differences-from-the-mac-app).

## Using Toolshed

Type what you need in plain words and press Return to open the top match (`⌘K` on macOS, `Ctrl+Shift+Space` on Windows).

![Searching "make this pdf smaller" lists Compress PDF first](docs/images/search.png)

Add files, pick options, and run. Results save next to the originals (or to your default folder in Setup). Click a result to compare it side by side with the original, or drag it out. Each tool remembers its last settings, and long jobs show progress and can be cancelled.

![Compress Images showing the original and the result side by side, with the size of each file](docs/images/before-after.png)

Some tools preview live before running — Stitch Images updates as you reorder files or tweak options, Blur Faces overlays soft-edged ovals, and media tools show a Before & after preview.

![Stitch Images previewing three pictures joined top to bottom](docs/images/stitch-preview.png)

| Action | macOS | Windows |
|---|---|---|
| Choose files | `⌘O` | Choose files button / drag & drop |
| Run main action | `⌘Return` | `Ctrl+Enter` |
| Quick Look result | `Space` | `Space` |
| Undo last save (to Trash / Recycle Bin) | `⌘Z` | `Ctrl+Z` |
| Back / forward | `⌘[` / `⌘]` or swipe | `Alt+←` / `Alt+→` or title-bar buttons |
| Setup | `⌘,` | Setup (bottom of navigation pane) |

## Workspaces

Open one PDF, video, or audio file to apply several edits in a row. Pick tools from the top strip, apply, and move to the next; unrelated outputs (frames, GIFs, transcripts) save separately without replacing the file you're editing. Edits run on a temporary copy, with undo/redo and Save writing `name edited`.

![PDF workspace with the tool strip above the page list](docs/images/workspace-pdf.png)

![Audio workspace with a waveform and the trim controls](docs/images/workspace-audio.png)

## Recipes

Chain file tools together (e.g. resize → convert → strip metadata → zip). Click **New Recipe**, drag or click steps in order, and drop files onto the finished recipe to run them in one pass — only the final results are saved next to the originals. Enable **Watch a folder** to automatically process new files into a `Processed` subfolder while Toolshed is open.

![Recipe editor with three steps on the left and the tool list on the right](docs/images/recipe-editor.png)

## Ways in

- **Global search & launchers:** Spotlight & App Shortcuts (macOS), Raycast extension (macOS), `Ctrl+Shift+Space` (Windows), and `toolshed://tool/<id>`, `toolshed://search?q=<text>`, `toolshed://category/<name>` links on both platforms.
- **Files & OS:** Open With, Dock/window drop, Share menu, Finder Quick Actions, Control Center/widgets (macOS), File Explorer "Open in Toolshed" & Send to (Windows), and menu bar / notification-area tray.
- **CLI & MCP:** `toolshed` command and stdio MCP server (`--mcp`) on both platforms.

<details>
<summary><strong>Raycast setup (macOS)</strong></summary>

Requires [Raycast](https://www.raycast.com) and Node.js (`brew install node`).

1. Install Toolshed with `./build.sh release --install`.
2. Add the local extension:
   ```bash
   cd Raycast && npm install && npm run dev
   ```
   Press Ctrl-C once you see `ready - built extension successfully`.
3. Optional: add **Search Toolshed** under Raycast's *Manage Fallback Commands*.

Future runs of `./build.sh` regenerate and rebuild the extension automatically.
</details>

<details>
<summary><strong>CLI & MCP setup</strong></summary>

**Claude Code:**
```bash
# macOS
claude mcp add --scope user toolshed -- /Applications/Toolshed.app/Contents/MacOS/Toolshed --mcp

# Windows (after install)
claude mcp add --scope user toolshed -- "$env:LOCALAPPDATA\Toolshed\bin\toolshed.exe" --mcp
```

Setup in the app includes copy buttons and a switch to disable agent access. File tools write new files next to originals and never overwrite or delete.

**CLI examples:**
```bash
toolshed --help
toolshed compress-image --quality 0.6 --max-side 2000 photo.jpg "other photo.png"
toolshed merge-pdfs a.pdf b.pdf
toolshed compress-video --help
```
</details>

<details>
<summary><strong>Dependencies & permissions</strong></summary>

**macOS (Homebrew):** `ffmpeg` (or `ffmpeg-full`), `yt-dlp`, `ghostscript`, `libreoffice`, `m1ddc`. Permissions requested on demand: Screen Recording, Microphone, Speech Recognition, Accessibility.

**Windows (`winget` / in-app):** `yt-dlp`, Deno, LibreOffice, 7-Zip, optional Ghostscript. FFmpeg is downloaded on first use into `%APPDATA%\Toolshed\bin`. Local models (PaddleOCR, IS-Net, Whisper, OPUS-MT, M2M100, Piper voices) download on demand with SHA-256 verification.
</details>

<details>
<summary><strong>Repository layout, search tuning & testing</strong></summary>

| Path | What it is |
|---|---|
| `Catalog/*.json` | Shared tool list and phrase database, plus `Catalog/synonyms.json` |
| `Sources/ToolshedCore` | macOS catalog loader and search engine |
| `Sources/Toolshed` | macOS SwiftUI app (`App/`, `Components/`, `Tools/`) |
| `Raycast/` | Generated Raycast extension |
| `windows/` | Windows 11 Rust + Tauri 2 build (see [windows/README.md](windows/README.md)) |
| `docs/images/` | Screenshots for both platforms |

**Search tuning:** edit `Catalog/<category>.json` or `Catalog/synonyms.json` and run `swift run -c release searchcheck` (macOS) or `cargo run -p toolshed-core --bin searchcheck` (Windows).

**Tests:** `./check-tools.sh` runs headless tool checks on macOS; `cargo test -p toolshed-tools-<group>` runs Windows tool crate tests.
</details>

## Release notes

See [release-notes](release-notes/README.md) for version history, and the [GitHub Releases page](https://github.com/yypark120/toolshed/releases) for downloads.

## Credits

Contact yypark@umich.edu

## License

MIT.
