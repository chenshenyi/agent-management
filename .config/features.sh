#!/bin/sh
# 主程式單獨建置時，每個依賴開的 feature 要跟整個 workspace 一起建置時相同。
# 不同的話 `cargo test --bin agent-management` 與 `cargo test --workspace` 各有一份產物，連 Slint 都要多編一次。
# 修法：在根目錄的 Cargo.toml 替主程式開同樣的 feature（例：getrandom）
set -eu
tree() { cargo tree --locked --prefix none --edges normal,build,dev --format '{p}|{f}' "$@" | sed 's/ (.*)|/|/; s/ (\*)$//' | sort -u; }
whole=$(mktemp) && alone=$(mktemp)
trap 'rm -f "$whole" "$alone"' EXIT
tree --workspace >"$whole"
tree --package agent-management >"$alone"
extra=$(comm -13 "$whole" "$alone")
if [ -n "$extra" ]; then
  echo "features: 這些依賴在只建主程式時開的 feature 跟整個 workspace 不同，會重複編譯：" >&2
  printf '%s\n' "$extra" >&2
  exit 1
fi
