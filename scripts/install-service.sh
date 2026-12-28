#!/bin/sh
# Install once. Rebuilding the editor must never replace the granted service.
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
    printf '保留已安裝的 %s\n' "$app"
    exit 0
fi
if [ -S "$state/desktop-v1.sock" ]; then
    echo '請先用 rustomation service shutdown 結束閒置服務。' >&2
    exit 1
fi
cargo build --locked --no-default-features --bin rustomation-service
tmp=$(mktemp -d "$HOME/Applications/.rustomation.XXXXXXXX")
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
  <key>CFBundleVersion</key><string>1</string>
  <key>LSUIElement</key><true/>
  <key>NSAccessibilityUsageDescription</key><string>依照腳本在指定視窗點擊、按鍵或輸入文字。</string>
  <key>NSScreenCaptureUsageDescription</key><string>擷取指定視窗，辨識定位文字和檢查操作結果。</string>
</dict>
</plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign "${CODESIGN_IDENTITY:--}" "$bundle"
codesign --verify --strict "$bundle"
if [ -d "$app" ]; then
    previous=$(codesign -d -r- "$app" 2>&1 | sed -n 's/^.*designated => //p')
    if [ -z "$previous" ] || ! codesign --verify -R="$previous" "$bundle" >/dev/null 2>&1; then
        echo '服務簽章已改變，macOS 可能要求重新授權。' >&2
    fi
    mv "$app" "$tmp/previous-service-backup"
    echo "上一版備份在 $tmp/previous-service-backup"
fi
if ! mv "$bundle" "$app"; then
    if [ -d "$tmp/previous-service-backup" ]; then mv "$tmp/previous-service-backup" "$app"; fi
    exit 1
fi
if [ ! -d "$tmp/previous-service-backup" ]; then rmdir "$tmp"; fi
printf '已安裝 %s\n' "$app"
