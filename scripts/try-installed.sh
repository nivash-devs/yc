#!/usr/bin/env bash
# Installs the finished app like a user would, starts it and removes it again. Args: the installer
set -euo pipefail
installer="$1"
export ARDENT_DATA="$(mktemp -d)"

if [[ "$(uname)" == Darwin ]]; then
  disk="$(mktemp -d)"
  hdiutil attach "$installer" -nobrowse -mountpoint "$disk"
  rm -rf "/Applications/Ardent.app"
  cp -R "$disk/Ardent.app" /Applications/
  hdiutil detach "$disk"
  codesign --verify --deep --strict --verbose=2 "/Applications/Ardent.app"
  engine="/Applications/Ardent.app/Contents/Resources/engine/llama/llama-server"
  app="/Applications/Ardent.app/Contents/MacOS/ardent"
else
  ARDENT_DATA="$(cygpath -w "$ARDENT_DATA")"
  MSYS_NO_PATHCONV=1 "$installer" /S
  place="$(cygpath "$LOCALAPPDATA")/Ardent"
  engine="$place/engine/llama/llama-server.exe"
  app="$place/ardent.exe"
fi

"$engine" --version
"$app" &
running=$!
sleep 20
kill -0 "$running" || { echo "The app closed by itself"; exit 1; }
ls "$ARDENT_DATA"
test -f "$ARDENT_DATA/index.db"
kill "$running"
wait "$running" || true

if [[ "$(uname)" == Darwin ]]; then
  rm -rf "/Applications/Ardent.app"
else
  sleep 2
  MSYS_NO_PATHCONV=1 "$place/uninstall.exe" /S
  for _ in $(seq 30); do [[ -e "$app" ]] || break; sleep 1; done
  [[ ! -e "$app" ]] || { echo "The uninstaller left the app behind"; exit 1; }
fi
echo "Installed, started and removed"
