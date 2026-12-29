#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

# Keep the app outside the source tree tracked by Git. Sign the bundle after
# copying the binary, so the signed code and the Rust build output stay separate.
app="$PWD/dist/service/Rustomation.app"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
./scripts/install-service.sh
cargo build --locked -p rustomation --bin rustomation
mkdir -p "$app/Contents/MacOS"
install -m 755 "$CARGO_TARGET_DIR/debug/rustomation" "$app/Contents/MacOS/Rustomation"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>dev.bendwarn.rustomation.editor</string>
  <key>CFBundleExecutable</key><string>Rustomation</string>
  <key>CFBundleDisplayName</key><string>Rustomation</string>
  <key>CFBundleName</key><string>Rustomation</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign "${CODESIGN_IDENTITY:--}" "$app"
codesign --verify --strict "$app"
install -m 755 "$CARGO_TARGET_DIR/debug/rustomation" "$PWD/dist/service/rustomation"
./scripts/trust-client.sh "$app/Contents/MacOS/Rustomation"
./scripts/trust-client.sh "$PWD/dist/service/rustomation"
printf '%s\n' "$app"
