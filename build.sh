#!/bin/zsh
# Builds Toolshed.app into ./build. Usage: ./build.sh [debug|release] [--open|--install]
#   --install  copies the app to /Applications (where macOS indexes app actions for Spotlight) and opens it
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

# One Spotlight action (App Intent) per catalog tool.
python3 Support/gen-intents.py
# One Raycast command per catalog tool (Raycast/), opened through toolshed:// links.
python3 Support/gen-raycast.py

swift build -c "$CONFIG" --product Toolshed
BIN="$(swift build -c "$CONFIG" --show-bin-path)/Toolshed"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Toolshed"
cp Support/Info.plist "$APP/Contents/Info.plist"
cp -R Catalog "$APP/Contents/Resources/Catalog"
# App Intents metadata (Spotlight actions and App Shortcuts). SwiftPM compiles the intents but
# doesn't run Apple's metadata step, so run it here using the compiler's const-value output.
if [[ -n "${DEVELOPER_DIR:-}" ]]; then
  OBJ=".build/out/Intermediates.noindex/Toolshed.build/${(C)CONFIG}/Toolshed-p.build/Objects-normal/arm64"
  META="$(mktemp -d)"
  ls "$OBJ"/*.swiftconstvalues > "$META/constvals.txt" 2>/dev/null || true
  if xcrun appintentsmetadataprocessor --output "$META" --toolchain-dir "$DEVELOPER_DIR/Toolchains/XcodeDefault.xctoolchain" \
       --module-name Toolshed --sdk-root "$(xcrun --show-sdk-path)" \
       --xcode-version "$(xcodebuild -version | awk '/Build version/ {print $3}')" --platform-family macOS \
       --deployment-target 26.0 --target-triple arm64-apple-macos26.0 --source-file-list "$OBJ/Toolshed.SwiftFileList" \
       --swift-const-vals-list "$META/constvals.txt" --force >/dev/null 2>&1 && [[ -d "$META/Metadata.appintents" ]]; then
    cp -R "$META/Metadata.appintents" "$APP/Contents/Resources/Metadata.appintents"
    echo "Spotlight actions: $(python3 -c "import json;print(len(json.load(open('$META/Metadata.appintents/extract.actionsdata'))['actions']))") bundled"
  else
    echo "Spotlight actions: metadata step failed (app still works; tools are in Spotlight as content)"
  fi
  rm -rf "$META"
fi

# App icon: the Icon Composer version (adapts to light/dark/tinted) when Xcode's actool is
# available, otherwise the pre-rendered dark .icns.
[[ -f Support/AppIcon.icns ]] || swift Support/make-icon.swift
cp Support/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
if [[ -n "${DEVELOPER_DIR:-}" ]] && xcrun actool Support/AppIcon.icon --compile "$APP/Contents/Resources" \
     --platform macosx --minimum-deployment-target 26.0 --app-icon AppIcon --target-device mac \
     --output-partial-info-plist /tmp/toolshed-icon-partial.plist >/dev/null 2>&1; then
  echo "Icon: adaptive (Icon Composer)"
else
  echo "Icon: fixed dark .icns"
fi

# Sign with an "Apple Development" identity if one exists (keeps macOS permissions
# stable across rebuilds); otherwise ad-hoc sign, which is fine for personal use.
IDENTITY="$(security find-identity -v -p codesigning | awk -F'"' '/Apple Development/ {print $2; exit}')"
codesign --force --deep --sign "${IDENTITY:--}" "$APP" >/dev/null
echo "Built $APP (signed: ${IDENTITY:-ad-hoc})"

if [[ "${2:-}" == "--open" ]]; then open "$APP"; fi
if [[ "${2:-}" == "--install" ]]; then
  pkill -x Toolshed 2>/dev/null && sleep 1 || true
  rm -rf /Applications/Toolshed.app
  cp -R "$APP" /Applications/Toolshed.app
  # Forget the copy in ./build so Spotlight and Finder actions point at the installed app.
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -u "$PWD/$APP" 2>/dev/null || true
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f /Applications/Toolshed.app
  /System/Library/CoreServices/pbs -update 2>/dev/null || true
  open /Applications/Toolshed.app
  echo "Installed to /Applications/Toolshed.app"
fi

# Rebuild the Raycast extension into Raycast's extensions folder so catalog changes show up there.
# Raycast picks it up once it has been imported (see README). Never fatal.
if [[ -d /Applications/Raycast.app ]] && command -v npm >/dev/null; then
  if ( cd Raycast && { [[ -d node_modules ]] || npm install --silent --no-fund --no-audit; } \
       && npx ray build -e dist -I >/dev/null 2>&1 ); then
    echo "Raycast: extension rebuilt"
  else
    echo "Raycast: extension build failed (run 'cd Raycast && npx ray build -e dist' to see why)"
  fi
fi
