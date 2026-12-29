#!/bin/sh
# Keep the installed worker when rebuilding the editor.
set -eu
cd "$(dirname "$0")/.."
app="$HOME/Applications/Rustomation Service.app"
state="$HOME/.rustomation"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
case "${1:-}" in
  ''|--update) ;;
  *) echo "usage: $0 [--update]" >&2; exit 2 ;;
esac
if [ -L "$state" ] || [ -L "$app" ]; then
    echo '拒絕透過符號連結安裝服務。' >&2
    exit 1
fi
mkdir -p "$HOME/Applications"
mkdir -p -m 700 "$state"
if [ "$(stat -f '%u:%Lp' "$state")" != "$(id -u):700" ]; then
    echo '請確認 ~/.rustomation 屬於目前使用者且權限為 700。' >&2
    exit 1
fi
if [ -d "$app" ] && [ "${1:-}" != --update ]; then
    codesign --verify --strict "$app"
    build=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$app/Contents/Info.plist")
    if ! [ "$build" -ge 2 ] 2>/dev/null; then
        echo '舊版服務仍使用內嵌 Driver。請先結束閒置服務，再執行 ./scripts/install-service.sh --update。' >&2
        exit 1
    fi
    printf '保留已安裝的 %s\n' "$app"
    exit 0
fi
cargo build --locked -p rustomation --no-default-features --bin rustomation-service
tmp=$(mktemp -d "$HOME/Applications/.rustomation.XXXXXXXX")
trap 'if [ ! -e "$tmp/previous-service-backup" ]; then rm -rf "$tmp"; fi' EXIT
bundle="$tmp/Rustomation Service.app"
mkdir -p "$bundle/Contents/MacOS"
install -m 755 "$CARGO_TARGET_DIR/debug/rustomation-service" "$bundle/Contents/MacOS/rustomation-service"
cat > "$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>dev.bendwarn.rustomation.service</string>
  <key>CFBundleExecutable</key><string>rustomation-service</string>
  <key>CFBundleDisplayName</key><string>Rustomation Service</string>
  <key>CFBundleName</key><string>Rustomation Service</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>2</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign "${CODESIGN_IDENTITY:--}" "$bundle"
codesign --verify --strict "$bundle"
"$CARGO_TARGET_DIR/debug/rustomation-service" --install-staged-bundle "$bundle"
if [ -d "$tmp/previous-service-backup" ]; then
    echo "上一版備份在 $tmp/previous-service-backup"
fi
printf '已安裝 %s\n' "$app"
if [ -t 0 ] && [ -t 1 ] && [ ! -f "$state/ocr.json" ]; then
    if ! "$app/Contents/MacOS/rustomation-service" --ocr-setup; then
        echo 'OCR 語言驗證未完成。可在 CLI 安裝後執行 rustomation ocr-setup 重試。' >&2
    fi
fi
