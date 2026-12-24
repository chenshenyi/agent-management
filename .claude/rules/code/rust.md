---
paths:
  - "**/*.rs"
  - "ui/**/*.slint"
  - "Cargo.toml"
---

# Rust 守則

適用範圍：`src/`、`crates/`、`ui/`、`build.rs`。lint 與例外寫法見 `lints.md`，註解與命名見 `comments.md`。

## 1. 執行與驗證

- Rust 版本以 `.config/mise/config.toml` 為準，一律經 mise：`mise run app -- <子命令>`、`mise run package`。
- 改完跑 `mise run check`（格式、LFS 大檔、密鑰、資料夾規模、clippy、測試、cargo-deny、cargo-machete），必須全過。
- 新增依賴要在 `Cargo.toml` 寫一行註解說明用途。
- 測試把 `XDG_DATA_HOME`、`XDG_CONFIG_HOME` 指到暫存目錄，repo 用合成的；需要跑真的 claude 時用便宜的模型，會用到使用者的額度。

## 2. 錯誤模型

- 純函式預期中的失敗回傳 `Result<T, String>`；有副作用的函式回傳 `Outcome<T>`（`crates/core/src/problem.rs`）。
  `Fatal` 結束碼 1；`Refused`（目前狀態不允許、什麼都沒改）結束碼 3。只在 `main` 決定怎麼結束。
- I/O 錯誤在該函式轉成 `Problem`，訊息寫清楚是哪個檔案、哪一步。

## 3. 結構

- **functional core, imperative shell**：解析與狀態推導（`State::derive`、`claude::*_args`）是純函式。
- CLI 與視窗呼叫 `actions/` 的同一個函式；`cli/` 只做參數解析與印出，`gui/` 只做輸入與顯示。
- 外部指令（`git`、`claude`、`kill`、開終端機）一律 `Command::new(程式).args([...])`，不經 shell。
  外部指令用 `paths::command` 建立（帶使用者的 PATH）。例外只有 `paths::login_path` 與終端機啟動腳本（值一律經 `claude::quote`）。

- 讀 git 狀態一律帶 `--no-optional-locks`，定時重讀才不會跟 agent 搶 `index.lock`。
- 右側欄的讀取用 `gui/inspector` 的世代編號丟掉過期結果，不用 `Gui::spawn`（那是給會改東西的動作）。

## 4. session 的安全

- 同一段對話同時只能有一個行程寫：啟動 claude 前先取得 `Store::acquire` 的鎖，狀態一律由鎖推導，不靠記下的 PID 猜。
- 停止要等整個行程群組消失，不是等鎖放開。
- 移除 session 只刪紀錄與它的快照 refs（`refs/agent-management/<id>/`）；抓下來 review 的 MR 在 `refs/agent-management-mr/`，由 `actions/remote/review.rs` 清。移除 worktree 保留分支；有 child、有 session 正在使用、或有未 commit 改動（沒帶 `--force`）時不移除。
- 只有 git 列為 linked worktree 的才會移除，repo 主要的 checkout 絕不動。
- 不寫目標 repo 的 `.claude/settings*.json`；外掛只經 `--plugin-dir` 帶入該次啟動。
- 做事用的設定一律經 `actions::config::config_for(目錄)`，不直接讀 `context.config`（那只是全域）。
- 市集 repo 的內容是別人的資料：名稱與路徑先檢查；建置與執行只在使用者看過來源與 commit、明確確認之後。
- Claude Code 的資料夾信任（`~/.claude.json`）只由 `actions/session/trust.rs` 寫：使用者看過路徑與會執行的東西、明確確認之後，只改那一個欄位；帶 `CLAUDECODE` 一律拒絕。
  不加自動信任的設定，開 session 的命令也不帶信任的旗標；檔案內容（帳號、密鑰）不進訊息或記錄。
- `full` 級 plugin 不進沙箱：只在使用者另外信任後安裝，帶 `CLAUDECODE` 的環境一律拒絕（agent 不能自己放行自己）。

## 5. 視窗（Slint）

- 畫面在 `ui/`；顏色、圓角、字級、間距、陰影都用 `Theme`（`ui/theme.slint`），不寫字面值；膠囊形狀用 `self.height / 2`。
  浮起來的面板（下拉、彈窗、狀態列小視窗）一律用 `controls/popup/popup-card.slint` 的 `PopupCard`；頁面裡的小標題用 `Subheading`。
  新增顏色：先在 `crates/features/theme/default.toml`（深色、淺色各一個）與 `TOKENS` 加語意名稱，再加進 `ui/theme.slint` 的 `Colors` 與 `src/gui/theme.rs` 的 `fields!`；
  不寫字面色碼，主題 plugin 才換得掉。
  Rust 要產生帶顏色的文字（語法上色、行內程式碼）時從 `Theme` 讀（`gui/highlight.rs` 的 `Palette`），不在 Rust 裡寫色碼。
  改完要看過截圖，深淺色都要能讀。
- 按鈕、輸入框、下拉選單用 `ui/controls/` 的自繪元件，不用 std-widgets 的（只用 ScrollView、ListView、AboutSlint）。
- **先想能不能少放**：一列或一區只露出一個最常用的按鈕，其他收進「⋯」（`MoreButton`；分頁交 `more`），最多展開一層。
  一個畫面最多一個主要按鈕，清單裡每一列都有的按鈕用一般樣式；危險的紅色只用在確認對話框與單獨一顆的破壞性按鈕。
  現在不能按的就不要畫，但留著它的位置或讓它在最外側，旁邊的東西才不會移到游標底下；收起來的東西會影響結果時（填過的搜尋條件、改過的進階設定）要看得出來。
- 設定是完整的頁面（`ui/pages/settings/`），照區塊分 `Card`；對話框（`Modal`）只用在需要輸入或確認的動作：新增與移除 worktree、取代前的預覽、輸入名稱（重新命名、新增檔案）、移到垃圾桶前的確認。
- 改到視窗事件時把事件實際觸發一次：`RefCell` 重複借用只有執行時才會 panic。
- Slint 的 Royalty-free License 要求顯示 Slint 的標示：設定頁與起始畫面的 `AboutSlint` 不可移除。

## 6. 測試

- 單元測試寫在各模組的 `#[cfg(test)] mod tests`；需要檔案系統的用 `tempfile::tempdir()`。
- 失敗案例斷言原因字串；多組輸入用陣列迴圈並在 assert 訊息帶出輸入。

## 7. 行數是成本

新增 helper、模組或抽象前，先確認它能移除等量以上的程式碼，或換到型別安全這類明確的好處。
