# Toolshed

macOS app built with SwiftPM. `README.md` describes the app and catalog.

## Build and check
- While iterating, use `./build.sh debug` (add `--open` to launch it). After a one-line change it takes seconds; a release build takes minutes because Swift recompiles the whole app.
- Run `./build.sh release --install` once, when the change is finished.
- Search changes: `swift run searchcheck`. Tool code changes: `./check-tools.sh`.
