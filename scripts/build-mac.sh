#!/bin/sh
# Build dist/Hushtype.app: a double-clickable Mac app with its own icon and permissions.
set -e
cd "$(dirname "$0")/.."
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"
cargo build --release
APP=dist/Hushtype.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/hushtype "$APP/Contents/MacOS/hushtype"

# Icon: assets/icon-1024.png -> Hushtype.icns
SET=$(mktemp -d)/Hushtype.iconset
mkdir -p "$SET"
for s in 16 32 128 256 512; do
  sips -z $s $s assets/icon-1024.png --out "$SET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2)); sips -z $d $d assets/icon-1024.png --out "$SET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$SET" -o "$APP/Contents/Resources/Hushtype.icns"

VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Hushtype</string>
  <key>CFBundleDisplayName</key><string>Hushtype</string>
  <key>CFBundleIdentifier</key><string>app.hushtype.Hushtype</string>
  <key>CFBundleExecutable</key><string>hushtype</string>
  <key>CFBundleIconFile</key><string>Hushtype</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <!-- Hushtype works in the background (no window): without this, App Nap throttles it and the
       translator takes minutes instead of seconds to get ready, and listening falls behind. -->
  <key>NSAppSleepDisabled</key><true/>
  <key>NSAudioCaptureUsageDescription</key><string>Hushtype listens to what your computer plays to show live subtitles. Audio is processed on this Mac and never saved.</string>
  <key>NSMicrophoneUsageDescription</key><string>Hushtype listens only while you hold the dictation shortcut. Audio is processed on this Mac and never uploaded.</string>
</dict>
</plist>
PLIST
# Ad-hoc signature so macOS can track its permissions (not notarized; for testing on this Mac).
# Sign with a stable local certificate when there is one ("Hushtype Dev" in the login keychain),
# so macOS keeps the Accessibility/Microphone permissions across rebuilds. An ad-hoc signature
# changes on every build and macOS then asks again. Neither is enough for other Macs (needs Developer ID).
ID=$(security find-identity -p codesigning 2>/dev/null | awk '/"Hushtype Dev"/ {print $2; exit}')
codesign --force --deep --sign "${ID:--}" "$APP"
echo "Built $APP"
