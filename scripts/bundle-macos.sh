#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

# Keep the app outside the source tree tracked by Git. Sign the bundle after
# copying the binary, so the signed code and the Rust build output stay separate.
app="$PWD/dist/Rustomation.app"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked

# Check the same identity requirement as the previous installation. In
# particular, the Bundle ID can stay unchanged while an ad hoc CDHash changes.
previous_requirement=''
if [ -d "$app" ]; then
    previous_requirement=$(codesign -d -r- "$app" 2>&1 | sed -n 's/^.*designated => //p')
fi
mkdir -p "$app/Contents/MacOS"
install -m 755 "$CARGO_TARGET_DIR/debug/rustomation" "$app/Contents/MacOS/Rustomation"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>dev.bendwarn.rustomation</string>
  <key>CFBundleExecutable</key><string>Rustomation</string>
  <key>CFBundleDisplayName</key><string>Rustomation</string>
  <key>CFBundleName</key><string>Rustomation</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAccessibilityUsageDescription</key><string>依照你執行的腳本讀取控制項並點擊指定視窗。</string>
  <key>NSScreenCaptureUsageDescription</key><string>擷取你選定的視窗，以辨識文字、預覽點位和檢查操作結果。</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign "${CODESIGN_IDENTITY:--}" "$app"
codesign --verify --strict "$app"
if [ -n "$previous_requirement" ] && ! codesign --verify -R="$previous_requirement" "$app" >/dev/null 2>&1; then
    printf '%s\n' 'Rustomation 的簽章身分已變更。即使開關顯示已開啟，macOS 仍可能拒絕舊授權。' \
        '請在 App 按「重新檢查」。若仍缺少權限，請參閱 README 的「開關已開啟但 App 仍顯示操作中止」。' >&2
fi
printf '%s\n' "$app"
