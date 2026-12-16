---
paths:
  - "**/*.rs"
  - "Cargo.toml"
  - ".config/clippy.toml"
---

# Lint 例外與錯誤處理

lint 設定在 `Cargo.toml` 的 `[lints]`（clippy all／pedantic／nursery 加上禁止 panic、印出、`as` 轉型等，全部 deny）與 `.config/clippy.toml`。

- 正式程式碼不能 panic：用 `?`、`Option`／`Result` 的組合子與 `get()`，每種失敗都是錯誤型別的一個情況（見 `rust.md` 第 2 節）。
  測試可以用 `unwrap`／`expect`／`panic!`／索引（`.config/clippy.toml` 只對測試放寬）。
- 例外只用 `#[expect(lint, reason = "...")]`，掛在最小範圍的單一 item 上；lint 不再觸發時 `expect` 會報錯，那時拿掉。
  - 只有巨集產生、沒有 item 可掛的程式碼（`src/gui/ui.rs` 的 `slint::include_modules!`）用模組層級的 `#![expect]`，理由寫出巨集名稱。
- 印出只在兩處：`cli/mod.rs` 的 `print_lines`（stdout）與 `main.rs` 的 `report_failure`（stderr），各自用 `#[expect]` 放行。
- 要放寬 `[lints]` 或 `.config/clippy.toml` 先說明理由並跟使用者確認。
  目前刻意沒開的只有 `unreachable_pub`（單一 binary crate，跟 `clippy::redundant_pub_crate` 互相矛盾）。
- 格式化用 `mise run fmt`（直接跑 `cargo fmt` 不會讀 `.config/rustfmt.toml`）。
