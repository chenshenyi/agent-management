# 開發

## 環境

需要 macOS 與 [mise](https://mise.jdx.dev)。新 clone 先 `mise trust && mise install`：裝好固定版本的工具，
並把 git hooks 指到 `.config/git/hooks`。

| 任務 | 做什麼 |
|---|---|
| `mise run app -- <子命令>` | 跑本程式；沒有子命令就開視窗 |
| `mise run fmt` | 格式化（`cargo fmt` 不讀 `.config/rustfmt.toml`） |
| `mise run check` | push 前：格式、大檔、密鑰、資料夾規模、clippy、測試、依賴 |
| `mise run package` | 打包成 .app 並裝到 `~/Applications` |
| `mise run bench -- …` | 假資料與壓測（[bench/README.md](../bench/README.md)） |
| `mise run lines` | `Lines` 畫面元件的示範視窗（打字、注音、大量輸出） |

## 程式結構

依賴方向：`cli/`、`gui/` → `actions/` → `model/`、`system/`。`actions/` 是視窗與命令列共用的動作；`model/` 是不碰畫面的資料與規則。

| 位置 | 內容 |
|---|---|
| `actions/` | 共用的動作：`session/`（開、回覆、停止、排隊 `queue`、權限確認 `approval`、歷史對話 `past`）、`worktree`、`inspect`（右側欄）、`fileops`（檔案增刪改）、`config`（資料夾層級的設定與信任）、`plugins/`（移除與加回、市集、安裝、叫外部 plugin）、`todo`、`usage`、`commands` |
| `model/session/` | session 的資料與狀態推導、狀態檔與鎖、排隊的訊息、claude 參數、對話紀錄（`transcripts`，只讀） |
| `model/workspace/` | `workspace.json`、資料夾掃描（`scan`）、把樹攤平成列（`tree`）、側欄列的整理（`arrange`：搜尋、導引線、底色層數） |
| `model/inspect/` | `git/`（狀態、歷史、暫存分區、commit 提示）、`find/`（檔案樹、搜尋、取代、相對路徑工具）、`diff`（diff 與檔案內容變成畫面的行、折行、收合） |
| `model/` 其他 | `trust`（Claude Code 是否信任某資料夾）、`settings`（設定的定義表，設定頁與 `config` 都照它）、`layers`（資料夾層級的合併規則）、`plugins/`（功能目錄：名稱、tag、原始檔，`build.rs` 照它算行數；`external` 是市集與協定的格式）、`todo`、`completion`（輸入框補完）、`quote`（反白引用）、`usage/`（token 用量與訂閱額度）、`performance/`（系統效能的資料與文字）、`panel`（版面與命令列操作視窗的命令） |
| `system/` | 錯誤、XDG 位置、設定檔、git、`gh`（`forge`）、不休眠（`awake`）、系統讀值（`metrics/`） |
| `cli/` | 參數解析與輸出：`app/`（設定、視窗）、`work/`（session、worktree、檔案、git、待辦） |
| `gui/main/` | 左側欄與中間區：`cards`（卡片）、`view`（資料計算）、`events`、`external`（命令列送來的視窗命令）、`monitors/`（背景查的 MR、領先落後、用量與系統效能） |
| `gui/inspector/` | 右側欄與檔案畫面：`tabs/`（文件、搜尋、Git、待辦，檔案操作 `ops`）、`viewer`、`layout`、`selection`、`past` |
| `gui/addons/` | 外部 plugin：背景輪詢、狀態列與卡片、分頁（`tab`）、市集工作 |
| `gui/` 其他 | `dialogs/`、`settings/`、`chrome`（標題列與紅黃綠按鈕） |
| `ui/` | `controls/`（自繪元件）、`pages/`、`dialogs/`、`icons/` |
| `bench/` | 假資料與壓測（獨立的 crate） |
| `crates/` | `ime`（輸入法修正）、`lines`（`Lines` 元件的資料與事件，不依賴 Slint）、`lines-demo`（示範視窗） |

視窗的資料夾與右側欄在選取後 30 ms 才更新（先讓側欄上底色、清掉中間區），所以命令列送來的視窗命令用 `select_now`。

## 行程

```
視窗／CLI ──啟動──> agent-management run <id>   （自成行程群組，持有 run.lock）
                        └─> claude --print …
open ──開終端機──> agent-management attach <id>  （持有 run.lock）
                        └─> claude --resume …
```

關掉視窗不影響背景執行中的 agent。

測試時改了 `XDG_DATA_HOME`，`mise` 會找不到已裝的工具而整套重裝；連 `MISE_DATA_DIR`、`MISE_CONFIG_DIR`、`MISE_STATE_DIR` 一起指回原本的位置。

診斷與還沒接的 claude／git 功能見 [roadmap.md](roadmap.md)，plugin 的設計草案見 [plugins.md](plugins.md)。
