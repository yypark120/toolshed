#!/bin/zsh
# Runs the headless tool checks (Tests/ToolChecks) against the app's tool code.
# Makes its own sample media in a temporary folder. Usage: ./check-tools.sh
set -euo pipefail
cd "$(dirname "$0")"
XCODE_DEV="/Applications/Xcode.app/Contents/Developer"
[[ -d "$XCODE_DEV" ]] && export DEVELOPER_DIR="$XCODE_DEV"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
# No optimizer and one compile job per core: these are pass/fail checks, so compile time is what counts.
xcrun swiftc -Onone -j "$(sysctl -n hw.ncpu)" -swift-version 5 -target arm64-apple-macos26 -o "$WORK/toolchecks" \
  Sources/Toolshed/Components/*.swift Sources/Toolshed/Tools/*.swift Sources/Toolshed/App/SearchLog.swift \
  Tests/ToolChecks/main.swift
mkdir -p "$WORK/media"
"$WORK/toolchecks" "$WORK/media"
