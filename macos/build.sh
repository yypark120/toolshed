#!/bin/zsh
# Builds Toolshed.app into ./build. Usage: ./build.sh [debug|release] [--open|--install]
#   With no config, --install builds release and anything else builds debug, which rebuilds
#   after an edit several times faster.
#   --install  copies the app to /Applications (where macOS indexes app actions for Spotlight), opens it,
#              and puts the `toolshed` command on PATH
set -euo pipefail
cd "$(dirname "$0")"

CONFIG=""
ACTION=""
for arg in "$@"; do
  case "$arg" in
    --open|--install) ACTION="$arg" ;;
    *) CONFIG="$arg" ;;
  esac
done
if [[ -z "$CONFIG" ]]; then
  [[ "$ACTION" == "--install" ]] && CONFIG=release || CONFIG=debug
fi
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
cp -R ../Catalog "$APP/Contents/Resources/Catalog"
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
# actool takes about 10 s and the icon rarely changes, so its output is cached by the icon
# sources and the Xcode version.
ICON_OK=""
if [[ -n "${DEVELOPER_DIR:-}" ]]; then
  KEY="$( { xcodebuild -version; find Support/AppIcon.icon -type f -exec shasum {} + | sort; } | shasum | awk '{print $1}')"
  CACHE=".build/icon-cache/$KEY"
  if [[ ! -d "$CACHE" ]]; then
    mkdir -p .build/icon-cache
    OUT="$(mktemp -d .build/icon-cache/new.XXXXXX)"
    if xcrun actool Support/AppIcon.icon --compile "$OUT" \
         --platform macosx --minimum-deployment-target 26.0 --app-icon AppIcon --target-device mac \
         --output-partial-info-plist /tmp/toolshed-icon-partial.plist >/dev/null 2>&1; then
      mv "$OUT" "$CACHE"
    fi
  fi
  if [[ -d "$CACHE" ]]; then cp -R "$CACHE/." "$APP/Contents/Resources/"; ICON_OK=1; fi
fi
if [[ -n "$ICON_OK" ]]; then
  echo "Icon: adaptive (Icon Composer)"
else
  echo "Icon: fixed dark .icns"
fi

# App extensions. SwiftPM can't build them, so each is compiled with swiftc into Contents/PlugIns.
# An extension's entry point is Foundation's NSExtensionMain, and it has to be sandboxed.
SWIFT_OPT="-Onone"; [[ "$CONFIG" == release ]] && SWIFT_OPT="-O"
build_extension() { # <source folder> <name> <extra swiftc arguments…>
  local src="$1" name="$2"; shift 2
  local appex="$APP/Contents/PlugIns/$name.appex"
  mkdir -p "$appex/Contents/MacOS"
  cp "$src/Info.plist" "$appex/Contents/Info.plist"
  xcrun --sdk macosx swiftc $SWIFT_OPT -swift-version 5 -target arm64-apple-macos26.0 -application-extension \
    -parse-as-library -module-name "$name" -emit-executable -Xlinker -e -Xlinker _NSExtensionMain \
    -o "$appex/Contents/MacOS/$name" "$@" "$src"/*.swift
}
build_extension Extensions/Share ToolshedShare

# Widgets and Control Center controls. They share the intents file with the app and need their own
# App Intents metadata.
WIDGET_OBJ="$(mktemp -d)"
printf '["AppIntent","AppEnum","AppEntity","AppShortcutsProvider","EntityQuery","DynamicOptionsProvider"]' > "$WIDGET_OBJ/protocols.json"
printf '{"":{"const-values":"%s/widgets.swiftconstvalues"}}' "$WIDGET_OBJ" > "$WIDGET_OBJ/outputs.json"
build_extension Extensions/Widgets ToolshedWidgets -D WIDGET_EXTENSION -wmo \
  -Xfrontend -const-gather-protocols-file -Xfrontend "$WIDGET_OBJ/protocols.json" \
  -emit-const-values -output-file-map "$WIDGET_OBJ/outputs.json" \
  Sources/Toolshed/App/ControlIntents.swift Sources/Toolshed/Components/ControlState.swift
if [[ -n "${DEVELOPER_DIR:-}" ]]; then
  print -l "$PWD/Extensions/Widgets"/*.swift "$PWD/Sources/Toolshed/App/ControlIntents.swift" "$PWD/Sources/Toolshed/Components/ControlState.swift" > "$WIDGET_OBJ/sources.txt"
  print "$WIDGET_OBJ/widgets.swiftconstvalues" > "$WIDGET_OBJ/constvals.txt"
  RES="$APP/Contents/PlugIns/ToolshedWidgets.appex/Contents/Resources"
  mkdir -p "$RES"
  xcrun appintentsmetadataprocessor --output "$RES" --toolchain-dir "$DEVELOPER_DIR/Toolchains/XcodeDefault.xctoolchain" \
    --module-name ToolshedWidgets --sdk-root "$(xcrun --sdk macosx --show-sdk-path)" \
    --xcode-version "$(xcodebuild -version | awk '/Build version/ {print $3}')" --platform-family macOS \
    --deployment-target 26.0 --target-triple arm64-apple-macos26.0 --source-file-list "$WIDGET_OBJ/sources.txt" \
    --swift-const-vals-list "$WIDGET_OBJ/constvals.txt" --force >/dev/null 2>&1 || true
  [[ -d "$RES/Metadata.appintents" ]] || echo "Widgets: metadata step failed (their buttons won't work)"
fi
rm -rf "$WIDGET_OBJ"

# Sign with an "Apple Development" identity if one exists (keeps macOS permissions
# stable across rebuilds); otherwise ad-hoc sign, which is fine for personal use.
IDENTITY="$(security find-identity -v -p codesigning | awk -F'"' '/Apple Development/ {print $2; exit}')"
# The app and its widgets share a little state through an app group, which on macOS is named after
# the signing team. An ad-hoc build has no team, so there the widgets show no state or recent tools.
TEAM=""
[[ -n "$IDENTITY" ]] && TEAM="$(security find-certificate -c "$IDENTITY" -p | openssl x509 -noout -subject -nameopt multiline \
  | awk -F'= ' '/organizationalUnitName/ {print $2; exit}')"
ENT="$(mktemp -d)"
cp Extensions/Widgets/Widgets.entitlements "$ENT/widgets.plist"
plutil -create xml1 "$ENT/app.plist"
if [[ -n "$TEAM" ]]; then
  GROUP="$TEAM.local.toolshed"
  for plist in "$APP/Contents/Info.plist" "$APP/Contents/PlugIns/ToolshedWidgets.appex/Contents/Info.plist"; do
    plutil -insert ToolshedAppGroup -string "$GROUP" "$plist"
  done
  for plist in "$ENT/app.plist" "$ENT/widgets.plist"; do
    /usr/libexec/PlistBuddy -c "Add :com.apple.security.application-groups array" \
      -c "Add :com.apple.security.application-groups:0 string $GROUP" "$plist"
  done
fi
# Inside out: each extension with its own entitlements, then the app around them. (--deep would
# sign the extensions again and drop those.)
codesign --force --sign "${IDENTITY:--}" --entitlements Extensions/Share/Share.entitlements "$APP/Contents/PlugIns/ToolshedShare.appex" >/dev/null
codesign --force --sign "${IDENTITY:--}" --entitlements "$ENT/widgets.plist" "$APP/Contents/PlugIns/ToolshedWidgets.appex" >/dev/null
codesign --force --sign "${IDENTITY:--}" --entitlements "$ENT/app.plist" "$APP" >/dev/null
rm -rf "$ENT"
echo "Built $APP (signed: ${IDENTITY:-ad-hoc})"

if [[ "$ACTION" == "--open" ]]; then open "$APP"; fi
if [[ "$ACTION" == "--install" ]]; then
  pkill -x Toolshed 2>/dev/null && sleep 1 || true
  rm -rf /Applications/Toolshed.app
  cp -R "$APP" /Applications/Toolshed.app
  # Forget the copy in ./build so Spotlight and Finder actions point at the installed app.
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -u "$PWD/$APP" 2>/dev/null || true
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f /Applications/Toolshed.app
  /System/Library/CoreServices/pbs -update 2>/dev/null || true
  open /Applications/Toolshed.app
  echo "Installed to /Applications/Toolshed.app"

  # The `toolshed` terminal command: a wrapper script, put on PATH without sudo where possible.
  # A `toolshed` file that this script didn't write is never replaced.
  MARK="# Installed by Toolshed's build.sh"
  printf '#!/bin/sh\n%s\nexec /Applications/Toolshed.app/Contents/MacOS/Toolshed --cli "$@"\n' "$MARK" > build/toolshed
  chmod 755 build/toolshed
  DEST="" FOREIGN=""
  for dir in /opt/homebrew/bin /usr/local/bin; do
    file="$dir/toolshed"
    if [[ -e "$file" || -L "$file" ]] && { [[ -L "$file" ]] || ! grep -qxF "$MARK" "$file" 2>/dev/null; }; then
      FOREIGN="$file"
      break
    fi
    if [[ -w "$file" || ( ! -e "$file" && -d "$dir" && -w "$dir" ) ]]; then DEST="$file"; break; fi
  done
  if [[ "$(defaults read local.toolshed.app commandLineOff 2>/dev/null)" == 1 ]]; then
    echo "toolshed command: turned off in Setup"
  elif [[ -n "$FOREIGN" ]]; then
    echo "toolshed command: not installed, because $FOREIGN exists and isn't Toolshed's"
  elif [[ -n "$DEST" ]]; then
    cp build/toolshed "$DEST" && chmod 755 "$DEST"
    echo "toolshed command: $DEST"
  else
    echo "toolshed command: to install it, run:"
    echo "  sudo mkdir -p /usr/local/bin && sudo install -m 755 '$PWD/build/toolshed' /usr/local/bin/toolshed"
  fi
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
