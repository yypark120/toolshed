# Toolshed

A personal, offline Mac toolbox: 89 tools behind one "I need to…" search bar. Everything runs on this Mac. Nothing is uploaded and nothing uses AI.

## Build and run

```bash
./build.sh release --open
```

This builds `build/Toolshed.app` with Xcode's toolchain (it falls back to the Command Line Tools if Xcode is missing). Needs macOS 26 or later.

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

- **App icon:** drawn by `Support/make-icon.swift` (colors, glyph and layout are at the top of the file). Rerun it with `swift Support/make-icon.swift`, then rebuild.

- **Ad-hoc signing:** the app is signed ad-hoc, so after a rebuild macOS may ask again for the permissions above. Signing in to Xcode (Settings → Accounts) with a free Apple ID creates an "Apple Development" identity, which `build.sh` uses automatically.
- **Background helpers:** Clipboard History and mouse scroll reversal run only while Toolshed is open.
