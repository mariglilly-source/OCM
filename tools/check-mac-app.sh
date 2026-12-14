#!/bin/bash
# DMG를 열어 OCM.app을 켜 보고 화면을 <폴더>에 찍는다. GitHub의 맥에서 쓴다.
set -uo pipefail
out=${1:-shots}
mkdir -p "$out"
uname -m
hdiutil attach -quiet -nobrowse -mountpoint /tmp/ocm-disk OCM-*-mac.dmg || exit 1
rm -rf /tmp/OCM.app
cp -R /tmp/ocm-disk/OCM.app /tmp/OCM.app
hdiutil detach -quiet /tmp/ocm-disk
codesign --verify --deep --strict /tmp/OCM.app || exit 1
/tmp/OCM.app/Contents/MacOS/ocm-cli help || exit 1
data="$HOME/Library/Application Support/OCM"
failed=0
for language in en ko; do
  rm -rf "$data"
  defaults write -g AppleLanguages -array "$language"
  # Finder에서 연 것처럼 켠다.
  open --stdout "$out/$language.log" --stderr "$out/$language.log" /tmp/OCM.app
  sleep 12
  screencapture -x "$out/$language.png"
  if pgrep -x OCM >/dev/null; then echo "$language: running"; else echo "$language: NOT running"; failed=1; fi
  [ -s "$data/.orchestra/rooms.json" ] || { echo "$language: no data"; failed=1; }
  osascript -e 'tell application "OCM" to quit' || true
  sleep 3
  if pgrep -x OCM >/dev/null; then echo "$language: did not quit"; failed=1; pkill -x OCM; fi
  cat "$out/$language.log"
done
exit $failed
