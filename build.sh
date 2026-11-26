#!/bin/zsh
# Builds Toolshed.app into ./build. Usage: ./build.sh [debug|release] [--open]
set -euo pipefail
cd "$(dirname "$0")"

CONFIG="${1:-release}"
APP="build/Toolshed.app"

# Prefer full Xcode when it's installed and its license has been accepted.
XCODE_DEV="/Applications/Xcode.app/Contents/Developer"
if [[ -d "$XCODE_DEV" ]] && DEVELOPER_DIR="$XCODE_DEV" /usr/bin/xcrun xcodebuild -license check >/dev/null 2>&1; then
  export DEVELOPER_DIR="$XCODE_DEV"
  echo "Using Xcode toolchain"
else
  echo "Using Command Line Tools"
fi

swift build -c "$CONFIG" --product Toolshed
BIN="$(swift build -c "$CONFIG" --show-bin-path)/Toolshed"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Toolshed"
cp Support/Info.plist "$APP/Contents/Info.plist"
cp -R Catalog "$APP/Contents/Resources/Catalog"
[[ -f Support/AppIcon.icns ]] || swift Support/make-icon.swift
cp Support/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

# Sign with an "Apple Development" identity if one exists (keeps macOS permissions
# stable across rebuilds); otherwise ad-hoc sign, which is fine for personal use.
IDENTITY="$(security find-identity -v -p codesigning | awk -F'"' '/Apple Development/ {print $2; exit}')"
codesign --force --deep --sign "${IDENTITY:--}" "$APP" >/dev/null
echo "Built $APP (signed: ${IDENTITY:-ad-hoc})"

if [[ "${2:-}" == "--open" ]]; then open "$APP"; fi
