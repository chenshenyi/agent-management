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

## 程式結構

| 模組 | 內容 |
|---|---|
| `actions/` | 命令列與視窗共用的動作：`session`（開新、移除）、`worktree`（匯入、掃描、新增、改掛、移除）、`run`（背景執行）、`open`（終端機與停止） |
| `model/session/` | session 的資料與狀態推導、回報格式、Stop hook、狀態檔與鎖、claude 參數 |
| `model/workspace/` | `workspace.json`、資料夾掃描（`scan`）、把樹攤平成列（`tree`） |
| `system/` | 錯誤、XDG 位置、設定檔、git |
| `model/trust.rs` | Claude Code 是否信任某個資料夾 |
| `cli/` | 參數解析與輸出 |
| `gui/` | 視窗事件與顯示，`dialogs/` 是對話框 |
| `ui/` | `controls/`（自繪元件）、`pages/`、`dialogs/`、`icons/` |

## 行程

```
視窗／CLI ──啟動──> agent-management run <id>   （自成行程群組，持有 run.lock）
                        └─> claude --print …   ──Stop hook──> agent-management hook <id> --enforce
open ──開終端機──> agent-management attach <id>  （持有 run.lock）
                        └─> claude --resume …  ──Stop hook──> agent-management hook <id>
```

關掉視窗不影響背景執行中的 agent。
