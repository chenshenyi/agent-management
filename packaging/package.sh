#!/usr/bin/env bash
# 打包成「Agent Management.app」並安裝到 ~/Applications（mise run package）。
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

APP_NAME="Agent Management.app"
INSTALL_DIR="$HOME/Applications"
ICON_DIR="target/icon"
ICONSET="$ICON_DIR/AppIcon.iconset"

# 從 packaging/icon.svg 產生各尺寸 PNG，iconutil 合成 AppIcon.icns
rm -rf "$ICON_DIR"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    resvg -w "$size" -h "$size" packaging/icon.svg "$ICONSET/icon_${size}x${size}.png"
    resvg -w "$((size * 2))" -h "$((size * 2))" packaging/icon.svg "$ICONSET/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$ICONSET" -o "$ICON_DIR/AppIcon.icns"

cargo bundle --release --format osx
# 整包重新簽一次（ad-hoc）：連結器只簽了執行檔、沒有綁定 Info.plist，macOS 不讓這樣的 App 送通知
codesign --force --sign - --identifier io.github.agent-management "target/release/bundle/osx/$APP_NAME"
codesign --verify --strict "target/release/bundle/osx/$APP_NAME"
mkdir -p "$INSTALL_DIR"
rm -rf "${INSTALL_DIR:?}/$APP_NAME"
ditto "target/release/bundle/osx/$APP_NAME" "$INSTALL_DIR/$APP_NAME"
echo "已安裝：${INSTALL_DIR}/${APP_NAME}"
