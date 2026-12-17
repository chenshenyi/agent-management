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

## 程式結構

| 模組 | 內容 |
|---|---|
| `actions/` | 命令列與視窗共用的動作：`session/`（含歷史對話 `past`）、`worktree`、`inspect`（右側欄）、`fileops`（檔案增刪改）、`todo` |
| `model/session/` | session 的資料與狀態推導、回報格式、Stop hook、狀態檔與鎖、claude 參數 |
| `model/workspace/` | `workspace.json`、資料夾掃描（`scan`）、把樹攤平成列（`tree`） |
| `system/` | 錯誤、XDG 位置、設定檔、git（`git/changes` 是狀態、diff、commit） |
| `model/trust.rs` | Claude Code 是否信任某個資料夾 |
| `model/settings.rs` | 設定的定義表：設定頁與 `config` 命令都照它 |
| `model/todo.rs` | 待辦的資料與 `todos.json` 的讀寫（持鎖） |
| `model/session/transcripts.rs` | 讀 Claude Code 的對話紀錄（只讀），列出某資料夾的歷史 |
| `model/panel.rs` | 命令列操作開著的視窗、記住的版面 |
| `model/inspect/` | 右側欄的資料：檔案樹、內容搜尋、git 狀態與 diff 的解析 |
| `bench/` | 假資料與壓測（獨立的 crate） |
| `cli/` | 參數解析與輸出 |
| `gui/` | `main/`（側欄、資料夾與 session 頁）、`inspector/`（右側欄、檔案畫面、檔案操作 `ops`、待辦、歷史對話）、`chrome.rs`（標題列與紅黃綠按鈕）、`settings.rs`、`dialogs/` |
| `ui/` | `controls/`（自繪元件）、`pages/`、`dialogs/`、`icons/` |

## 行程

```
視窗／CLI ──啟動──> agent-management run <id>   （自成行程群組，持有 run.lock）
                        └─> claude --print …   ──Stop hook──> agent-management hook <id> --enforce
open ──開終端機──> agent-management attach <id>  （持有 run.lock）
                        └─> claude --resume …  ──Stop hook──> agent-management hook <id>
```

關掉視窗不影響背景執行中的 agent。

測試時改了 `XDG_DATA_HOME`，`mise` 會找不到已裝的工具而整套重裝；連 `MISE_DATA_DIR`、`MISE_CONFIG_DIR`、`MISE_STATE_DIR` 一起指回原本的位置。
