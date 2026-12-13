# Toolshed

A personal, offline Mac toolbox: 103 tools behind one "I need to…" search bar. Everything runs on this Mac. Nothing is uploaded and nothing uses AI.

## Build and run

```bash
./build.sh release --install
```

`--install` copies the app to `/Applications` (where macOS picks up its Spotlight actions) and opens it. Use `--open` to run it from `build/` instead.

This builds `build/Toolshed.app` with Xcode's toolchain (it falls back to the Command Line Tools if Xcode is missing). Needs macOS 26 or later.

## Ways in

- **Spotlight:** every tool is a Spotlight *action* (an App Intent generated from the catalog by `Support/gen-intents.py`), which Spotlight lists above files. Tools are also indexed as content with their search phrases, and each use boosts that tool's ranking. The 10 most common tools are App Shortcuts ("Compress Video with Toolshed").
- **Finder:** right-click files → Quick Actions/Services → "Compress with Toolshed", "Remove Background with Toolshed", "Open in Toolshed" and more (declared under `NSServices` in `Support/Info.plist`).
- **Menu bar:** clipboard history, Keep Awake, recent tools. The app keeps running there when the window is closed.
- **Setup** (sidebar or ⌘,): launch at login, menu bar icon, Homebrew packages, permissions, Spotlight reindex.

Long jobs show progress and can be cancelled; each tool remembers its last settings. Media tools show a Before & after preview (video and audio play, GIFs animate, PDFs and folders show thumbnails); Blur Faces previews live, with soft-edged ovals.

**Spotlight tips:** assign *quick keys* to the Toolshed actions you use most (Spotlight shows "Add quick keys" next to a result) to pin them to the top, and turn on *Launch at login* in Setup so actions don't have to start the app.

## Layout

| Path | What it is |
|---|---|
| `Catalog/*.json` | The tool list and phrase database, one file per category. Edit these to improve search. |
| `Catalog/synonyms.json` | Word and phrase synonyms applied to both queries and phrases ("shrink" → compress, "pic" → image). |
| `Sources/ToolshedCore` | Catalog loader and the search engine (synonyms, stemming, fuzzy matching, IDF weighting, direction-aware "X to Y"). |
| `Sources/Toolshed/App` | Window, sidebar, home and search UI, tool pages. |
| `Sources/Toolshed/Components` | Shared UI: glass panels, the drop-files-and-run view, text in/out view. |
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
- UI self-test: opens every tool page with a matching sample file and logs each one that loads. Put sample files (a video, audio, image, PDF, docx, …) in a folder, then run `open --env TOOLSHED_SELFTEST=/path/to/folder /Applications/Toolshed.app` and read `selftest.log` there. To open one tool with files (handy for screenshots): `open --env TOOLSHED_OPEN="tool-id|/path/a|/path/b" /Applications/Toolshed.app`, plus `--env TOOLSHED_OPEN_RUN=1` to press its button. Add `--env TOOLSHED_SELFTEST_RUN=1` to also press each file tool's main button on the samples and log a `RESULT ✓/✗` line per tool (two videos, two PDFs and two images let the merge tools run). Transcribe, Add Subtitles, Fix "App Is Damaged", Reset Permissions, Uninstall App and Batch Rename are never auto-run.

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
- **Accessibility:** Clean Keyboard, Mouse Fixes.

## Notes

- **Window glass:** the window is real Liquid Glass. `Components/WindowGlass.swift` puts AppKit's `NSGlassEffectView` behind a non-opaque window, so it refracts the desktop like Control Center does. SwiftUI's `.glassEffect` only bends what's inside the window, and a material is a plain blur. It uses the standard glass style with no tint of its own, so System Settings → Appearance → Liquid Glass and Reduce Transparency control it, as they do for Finder. A dimming layer over the glass keeps text contrast up.
- **Design:** modeled on Apple's own Mac apps. Home has a System Settings-style Quick Start (recent and essential tools in grouped lists) and App Store-style shelves per category; tool pages open with a Settings-pane header; search is one Spotlight-style glass panel. `Components/Design.swift` has the type helpers; `App/DesignCards.swift` has the icons, cards and shelves.
- **App icon:** `Support/AppIcon.icon` is an Icon Composer icon (light, dark and tinted, with Liquid Glass), generated by `swift Support/make-icon-composer.swift` and compiled by `build.sh` with Xcode's `actool`. Without Xcode the build falls back to the fixed dark `Support/AppIcon.icns` from `Support/make-icon.swift`.

- **Signing:** `build.sh` signs with your "Apple Development" certificate when one exists (Xcode → Settings → Accounts → Manage Certificates). This is required for Spotlight actions: macOS won't run App Intents from an app without a Team ID ("Unable to get teamId" in `linkd` logs). It also keeps privacy permissions across rebuilds. If the certificate shows as invalid, install Apple's WWDR G3 intermediate from apple.com/certificateauthority. Without a certificate the build falls back to ad-hoc signing.
- **Background helpers:** Clipboard History and mouse scroll reversal run only while Toolshed is open.

## License

MIT.
