#!/usr/bin/env bash
# 打包成「Agent Management.app」並安裝到 ~/Applications（mise run package）。
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

APP_NAME="Agent Management.app"
INSTALL_DIR="$HOME/Applications"

cargo bundle --release --format osx
mkdir -p "$INSTALL_DIR"
rm -rf "${INSTALL_DIR:?}/$APP_NAME"
ditto "target/release/bundle/osx/$APP_NAME" "$INSTALL_DIR/$APP_NAME"
echo "已安裝：${INSTALL_DIR}/${APP_NAME}"
