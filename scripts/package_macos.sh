#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

TARGET="${TARGET:-}"
if [[ "$TARGET" == "aarch64-apple-darwin" ]]; then
  ARCH="arm64"
elif [[ "$TARGET" == "x86_64-apple-darwin" ]]; then
  ARCH="x86_64"
else
  ARCH="$(uname -m)"
fi
VERSION="${VERSION:-0.0.3}"
APP_NAME="Phantom"
DIST_DIR="$ROOT/dist"
APP_DIR="$DIST_DIR/${APP_NAME}.app"
DMG_PATH="$DIST_DIR/${APP_NAME}-${VERSION}-macos-${ARCH}.dmg"
ICNS_SRC="$ROOT/assets/icons/Phantom.icns"

if [[ ! -f "$ICNS_SRC" ]]; then
  echo "=== Generating icon assets ==="
  swift "$ROOT/scripts/build_icons.swift"
fi

echo "=== Building Release Binaries (phantom, phantomd) ==="
CARGO_TARGET_ARGS=()
TARGET_RELEASE_DIR="$ROOT/target/release"
if [[ -n "$TARGET" ]]; then
  rustup target add "$TARGET"
  CARGO_TARGET_ARGS=(--target "$TARGET")
  TARGET_RELEASE_DIR="$ROOT/target/$TARGET/release"
fi
cargo build --release ${CARGO_TARGET_ARGS[@]+"${CARGO_TARGET_ARGS[@]}"} -p phantom-desktop -p phantomd

echo "=== Assembling ${APP_DIR} ==="
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$TARGET_RELEASE_DIR/phantom" "$APP_DIR/Contents/MacOS/phantom"
cp "$TARGET_RELEASE_DIR/phantomd" "$APP_DIR/Contents/MacOS/phantomd"
chmod 755 "$APP_DIR/Contents/MacOS/phantom" "$APP_DIR/Contents/MacOS/phantomd"
cp "$ICNS_SRC" "$APP_DIR/Contents/Resources/Phantom.icns"
printf 'APPL????' > "$APP_DIR/Contents/PkgInfo"

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Phantom</string>
  <key>CFBundleExecutable</key>
  <string>phantom</string>
  <key>CFBundleIconFile</key>
  <string>Phantom</string>
  <key>CFBundleIdentifier</key>
  <string>dev.phantom.terminal</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Phantom</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
EOF

plutil -lint "$APP_DIR/Contents/Info.plist"
codesign --force --deep --sign - "$APP_DIR"
codesign --verify --deep --strict "$APP_DIR"

echo "=== Packaging ${DMG_PATH} ==="
STAGING_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGING_DIR"' EXIT
cp -R "$APP_DIR" "$STAGING_DIR/"
ln -s /Applications "$STAGING_DIR/Applications"
for attempt in 1 2 3; do
  if hdiutil create -volname "$APP_NAME" -srcfolder "$STAGING_DIR" -ov -format UDZO "$DMG_PATH"; then
    break
  fi
  if [[ "$attempt" -eq 3 ]]; then
    echo "hdiutil create failed after 3 attempts" >&2
    exit 1
  fi
  sleep 2
done

echo "=== Packaged Deliverables ==="
ls -lh "$APP_DIR" "$DMG_PATH"
