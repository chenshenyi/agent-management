# 開發

## 環境

需要 macOS 與 [mise](https://mise.jdx.dev)。新 clone 先 `mise trust && mise install`：裝好固定版本的工具，
並把 git hooks 指到 `.config/git/hooks`。

| 任務 | 做什麼 |
|---|---|
| `mise run app -- <子命令>` | 跑本程式；沒有子命令就開視窗 |
| `mise run fmt` | 格式化（`cargo fmt` 不讀 `.config/rustfmt.toml`） |
| `mise run check` | push 前：格式、大檔、密鑰、資料夾規模、依賴的 feature、clippy、測試、依賴 |
| `mise run package` | 打包成 .app 並裝到 `~/Applications` |
| `mise run bench -- …` | 假資料與壓測（[bench/README.md](../bench/README.md)） |
| `mise run lines` | `Lines` 畫面元件的示範視窗（打字、注音、大量輸出） |

## 程式結構

依賴方向：`cli/`、`gui/` → `actions/` → `model/`、`system/` → `crates/`。`actions/` 是視窗與命令列共用的動作；`model/` 是核心的資料與規則；
各項功能不碰畫面的部分在 `crates/features/`。

| 位置 | 內容 |
|---|---|
| `actions/` | 共用的動作：`session/`（開、回覆、停止、排隊 `queue`、權限確認 `approval`、歷史對話 `past`）、`worktree`、`inspect`（右側欄）、`fileops`（檔案增刪改）、`config`（資料夾層級的設定與信任）、`plugins/`（移除與加回、市集、安裝、叫外部 plugin）、`todo`、`usage`、`commands` |
| `model/session/` | session 的資料與狀態推導、狀態檔與鎖、排隊的訊息、claude 參數 |
| `model/workspace/` | `workspace.json`、資料夾掃描（`scan`）、把樹攤平成列（`tree`）、側欄列的整理（`arrange`：搜尋、導引線、底色層數） |
| `model/` 其他 | `settings`（設定的定義表，設定頁與 `config` 都照它）、`layers`（資料夾層級的合併規則）、`plugins/`（功能目錄：名稱、tag、原始檔，`build.rs` 照它算行數）、`panel`（版面與命令列操作視窗的命令） |
| `system/` | 設定檔、呼叫 `claude` |
| `cli/` | 參數解析與輸出：`app/`（設定、視窗）、`work/`（session、worktree、檔案、git、待辦） |
| `gui/main/` | 左側欄與中間區：`cards`（卡片）、`view`（資料計算）、`events`、`external`（命令列送來的視窗命令）、`monitors/`（背景查的核可、待處理與用量） |
| `gui/inspector/` | 右側欄與檔案畫面：`tabs/`（文件、搜尋、Git、待辦，檔案操作 `ops`）、`viewer`、`layout`、`selection`、`past` |
| `gui/addons/` | plugin 的主機端：內建與外部 plugin（`host`）、背景輪詢、狀態列與卡片、分頁（`tab`；`addons/tabs/tree/` 是各分頁共用的檔案、資料夾與分組列）、市集工作 |
| `gui/web/` | 側欄與中間區的網頁：每一列一個網頁元件，把系統的網頁元件對齊版面、有東西蓋上來時藏起來、匯入 cookie 的對話框 |
| `gui/` 其他 | `dialogs/`、`settings/`、`chrome`（標題列與紅黃綠按鈕） |
| `ui/` | 畫面，自己一個 crate（`am-ui`：`build.rs` 編譯 `.slint`，`src/lib.rs` 只交出型別）。`controls/`（自繪元件；`popup/` 是浮層的外觀；`tree/` 是側欄與右側欄共用的導引線、箭頭、圖示與檔名）、`pages/`（`conversation/` 是 session 頁、回覆排版與分頁）、`dialogs/`、`icons/` |
| `bench/` | 假資料與壓測（獨立的 crate） |
| `crates/core/` | 錯誤型別、XDG 位置、外部指令、共用的 JSON 檔與檔案鎖（一律明確解鎖，理由見 `lock.rs`） |
| `crates/plugin-api/` | `Plugin` 介面與 plugin 交給畫面的資料型別 |
| `crates/features/` | `chat`（對話紀錄、權限確認、輸入框補完、反白引用、信任判斷）、`clean`（哪些是開發產物與快取、佔多少）、`diff`（diff 與檔案內容變成畫面的行）、`explorer`（檔案樹、搜尋、取代、git 輸出的解析）、`forge`（`gh`、`glab` 查 MR 與 issue）、`git`（worktree、狀態、歷史、快照）、`highlight`（語法上色的引擎、掃描資料夾有哪些檔案類型；語言定義在市集的 `lang-*` plugin）、`markdown`（把回覆與 markdown 檔切成排版用的區塊）、`table`（CSV 檔與 SQLite 資料庫讀成表格並修改）、`theme`（主題檔：語意顏色名稱與預設主題）、`market`（市集、外部 plugin 的協定與沙箱）、`todo`、`usage`（token 用量與訂閱額度） |
| `gui/terminal/` | 側欄與中間區的終端機：把 shell（`crates/features/terminal`，PTY）與畫面（`webview` 的 `Console`，裡面是 xterm.js）接起來；`live.rs` 是一個終端機 |
| `crates/` 其他 | `ime`（輸入法修正）、`lines`（`Lines` 元件的資料與事件，不依賴 Slint）、`lines-demo`（示範視窗）、`webview`（macOS 的網頁元件、它的 cookie，與終端機的畫面；xterm.js 的檔案與更新方法在 `assets/xterm/README.md`）、`notify`（系統通知與 Dock 圖示上的數字） |

### 建置時間

`.slint` 會編成四十多萬行 Rust，所以畫面自己一個 crate（`am-ui`）。不要讓 `crates/` 底下的套件依賴 `am-ui`，也不要把 `slint::include_modules!` 放回主程式。

2027-01-01 在 M2（8 核、24 GB）上量的「改一處之後 `cargo test --workspace --no-run`」：

| 改哪裡 | 之前 | 現在 |
|---|---|---|
| `src/` 的一個函式 | 40～49 秒 | 6 秒 |
| `.slint` 的一個數值 | 78 秒 | 26 秒 |
| 建過整個 workspace 之後第一次只建主程式（`--bin agent-management`） | 95 秒 | 0.2 秒 |

為了不重複編譯：

- **`[profile.dev]` 的 `lto = "off"` 不要拿掉**。有最佳化時 cargo 預設會在同一個 crate 的程式碼單元之間再做一次 LTO，增量編譯幾乎用不上。
  關掉之後 `am-ui` 也用 `opt-level = 1` 就好（0 沒有比較快，還會讓 `__eh_frame` 逼近 16 MB 的上限）。release 不受影響。
- **只建主程式與建整個 workspace 共用同一份產物**：依賴開的 feature 不同就會各編一份，連 Slint 都重來。`mise run features`（在 `check` 裡）會擋，修法寫在 `.config/features.sh`。
- **開發固定用同一個 worktree 與它自己的 `target/`**，換主題時在裡面從最新的 `master` 開分支；要同時做好幾件事才另外開。新的 worktree 要從零編一次（clippy 1 分 45 秒、測試 3 分 43 秒）：
  主程式與 `am-ui` 的產物帶著絕對路徑，把別人的 `target/` 複製過來也只省一半。不要讓兩個 worktree 共用一個 `CARGO_TARGET_DIR`，會互相蓋掉。
- 完整檢查只在要推之前跑一次，平常用 `cargo test --bin agent-management <名稱>` 跑改到的部分。

視窗的資料夾與右側欄在選取後 30 ms 才更新（先讓側欄上底色、清掉中間區），所以命令列送來的視窗命令用 `select_now`。

## 行程

```
視窗／CLI ──啟動──> agent-management run <id>   （自成行程群組，持有 run.lock）
                        └─> claude --print …
open ──開終端機──> agent-management attach <id>  （持有 run.lock）
                        └─> claude --resume …
```

關掉視窗不影響背景執行中的 agent。

測試分三種：各 crate 與模組裡的單元測試；`src/cli/e2e/`（`cargo test --test cli`）跑編好的執行檔、XDG 位置全指到暫存資料夾，
擋「寫到使用者真實位置」與命令列輸出悄悄變掉；`src/gui/layout_tests/` 用 Slint 測試後端建出真的視窗、量元件（選到的底色離邊緣至少 3 px、按鈕至少 24 px 見方；元件靠 `ui/build.rs` 帶的除錯資訊找到）；`am_theme::contrast` 檢查主題的字與底色對比。壓測見 `bench/README.md`。

測試時改了 `XDG_DATA_HOME`，`mise` 會找不到已裝的工具而整套重裝；連 `MISE_DATA_DIR`、`MISE_CONFIG_DIR`、`MISE_STATE_DIR` 一起指回原本的位置。

使用者看到的字一律叫 extension（跟 Claude Code 自己的 plugin 區分），舊的命令名 `plugin` 仍可用；
程式碼、`config.toml` 的 `[plugins]`、篩選的 `plugin:<名稱>`、`plugin.json` 與市集 repo 沿用 plugin 這個名字，指的是同一個東西。

### plugin 之間不互相依賴

- 做某個 plugin 的事之前問 `Context::enabled`（視窗是 `Gui::enabled`），不直接看停用清單：它依賴的被移除時也要停。
- 命令屬於誰寫在 `src/cli/owner.rs`，送給視窗的寫在 `Command::plugin`（`src/model/panel/`，視窗收到時再查一次），新增命令時編譯器會要你決定。用到別的 plugin 的動作在 `actions/` 裡用 `plugins::require` 檢查，或在它不在時少做那一部分。
- 好幾個 plugin 共用的程式放在核心那邊，不放在其中一個 plugin 的檔案裡。
- `src/cli/e2e/plugins/mod.rs` 試各種移除的組合：移除掉的命令要拒絕，留著的輸出要跟全部都在時一樣。可移除的 plugin 沒有列一個命令，測試就不過。

診斷與還沒接的 claude／git 功能見 [roadmap.md](roadmap.md)，plugin 的設計草案見 [extensions.md](extensions.md)。

## 顯示文字

畫面與命令列的字在程式裡一律寫英文，翻譯在語系 repo（`agent-management-locales`）的 `plugins/locale-*/messages.toml`：

| 在哪裡 | 怎麼寫 |
|---|---|
| Rust 的一句 | `tr("Stop")`；帶資料的 `trf!("{name} is not installed", name)`；有單複數的 `trn!` |
| `const`／`static` 的表 | `msg("Stop")`，顯示時 `.tr()` |
| `.slint` | `@tr("Stop")`、`@tr("{} files", count)` |
| 同一句英文要兩種翻法 | 帶情境：`tr_in("state", "Open")`、`@tr("state" => "Open")` |
| 命令列說明 | 命令與參數的 `///` 就是原文，執行時才翻 |

給程式看的值（JSON 的狀態、來源）不經過 `tr`。測試會擋寫死的中文。加了或改了句子之後補翻譯並檢查：

```sh
AM_MESSAGES=<檔案> cargo test --bin agent-management messages            # 全部的句子，語系檔的樣子
AM_LOCALES=<語系 repo>/plugins cargo test --bin agent-management messages # 每個語系都翻齊、沒有多的、佔位相同
AM_THEMES=<主題 repo>/plugins cargo test -p am-theme contrast # 市集的每個主題，文字與底色的對比都要夠
```

`.slint` 的 `@tr` 由 `gui/locale.rs` 接到同一份翻譯表；換語系時 Slint 自己重算，Rust 填進畫面的字由各處的 `relabel` 重填。

## 除錯：點選標記

Cmd+Option+D 開關，Esc 離開；命令列是 `ui pick [--off]`。整個視窗蓋一層，點哪裡就標記哪裡（十字線與圓圈），
卡片列出那個位置的座標與由外到內的元件（型別、id、位置、大小）。在卡片輸入想做的調整按 Enter，
座標、頁面、元件與你寫的調整整理成一段文字，直接送給開發本程式的 session：側欄裡本程式 repo 第一個 worktree 最上面的那個
（不管目前選到哪裡；agent 還在跑就排隊）。找不到或送不出去時放進剪貼簿。

## README 的截圖

截圖在 `docs/images/`（Git LFS），內容全是虛構的 repo 與對話。改到截圖裡的畫面時重拍，不用真實的資料：

- 把 `HOME` 指到暫存資料夾、清掉 `XDG_*` 與 `CLAUDE*`，畫面上的路徑就只會是 `~/…`；PATH 最前面放假的 `claude`、`gh`。
  假的 `claude` 寫對話紀錄時 JSON 不能有多餘空格，否則一問一答讀不到。
- 用 `ui select`、`ui tab`、`ui diff`、`ui usage`、`ui settings` 切畫面，視窗快照用 Slint 的 `take_snapshot`（暫時加，不 commit）。
- 主視窗深淺色各一張（`docs/images/hero/`），其他只裁相關的區塊。
