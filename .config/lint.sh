#!/bin/sh
# clippy，另外把 Slint 編譯器的警告（build.rs 以 cargo:warning 轉出，例如「layout stretches the height」，
# 分頁底色貼邊就是這種）也當成失敗：畫面版面的問題不能只印一行就過去
out=$(cargo clippy --workspace --all-targets --locked 2>&1)
status=$?
printf '%s\n' "$out"
[ "$status" -eq 0 ] || exit "$status"
if printf '%s\n' "$out" | grep -q '^warning: agent-management@'; then
  echo "lint: Slint 編譯器有警告（上面 warning: agent-management@…），版面要修，不能放著" >&2
  exit 1
fi
