#!/usr/bin/env bash
# Real tries on a Mac with a screen: reads and writes in TextEdit, Chrome and Safari, listens to a spoken sentence, then
# runs the app itself and takes pictures of it. Everything lands in ./tries.
set -uo pipefail
cd "$(dirname "$0")/.."
out="$PWD/tries"
mkdir -p "$out"
tests() { cargo test --manifest-path src-tauri/Cargo.toml --lib "$1" -- --ignored --nocapture --test-threads=1; }
shot() { screencapture -x "$out/$1.png"; }

for name in the_key_is_noticed a_note_is_read chrome_is_read safari_is_read apps_are_found a_picture_of; do
  (tests "on_a_mac_$name" & running=$!; (sleep 170; kill $running) 2>/dev/null & wait $running) > "$out/$name.txt" 2>&1
  echo "$name: $(grep 'test result' "$out/$name.txt" || echo 'did not end')" | tee -a "$out/summary.txt"
  shot "$name"
  pkill -x TextEdit; pkill -x Calculator; pkill -x Safari; pkill -f "Google Chrome"; sleep 1
done

disk="$(ls "$PWD"/src-tauri/target/debug/bundle/dmg/*.dmg 2>/dev/null | head -1)"
ARDENT_DISK="$disk" tests on_a_mac_the_app_is_replaced > "$out/update.txt" 2>&1
echo "update: $(grep 'test result' "$out/update.txt")" | tee -a "$out/summary.txt"

# The made-up files, and the models if there is time for them
export ARDENT_DATA="$PWD/testdata/.index"
clips="$(mktemp -d)"
say -o "$clips/one.wav" --data-format=LEI16@16000 "Open Safari and tell me what is new on WhatsApp"
say -o "$clips/two.wav" --data-format=LEI16@16000 "Tell her yes, but only after eight"
MAGIC_CLIPS="$clips" MAGIC_DATA="$ARDENT_DATA" tests recordings_are_written_down > "$out/voice.txt" 2>&1
echo "voice: $(grep 'test result' "$out/voice.txt")" | tee -a "$out/summary.txt"

app=src-tauri/target/debug/ardent
if [[ -x "$app" ]]; then
  "$app" > "$out/app.txt" 2>&1 &
  running=$!
  sleep 15
  shot app
  open -a "Google Chrome" src-tauri/tests/pages/mail.html
  sleep 6
  MAGIC_PRESS=once tests press_the_key > /dev/null 2>&1; sleep 2; shot drawer
  osascript -e 'tell application "System Events" to key code 53'; sleep 1
  MAGIC_PRESS=twice tests press_the_key > /dev/null 2>&1; sleep 4; shot reply-1; sleep 40; shot reply-2
  kill -0 $running && echo "app: runs" | tee -a "$out/summary.txt" || echo "app: closed by itself" | tee -a "$out/summary.txt"
  kill $running
fi
cat "$out/summary.txt"
