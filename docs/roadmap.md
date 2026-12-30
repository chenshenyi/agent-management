# 診斷與缺口（2026-12-18，2026-12-30 對照程式碼更新）

extension 的結構另見 [extensions.md](extensions.md)；MR review 與模擬器的計畫見 [plans/review-and-devices.md](plans/review-and-devices.md)。這裡列的 claude 旗標除非寫「使用中」，都只看過 `claude --help`（2.1.352），沒有實測行為。
做完的從清單拿掉。

## 診斷

### 可以改的

| 項目 | 現況 | 建議 |
|---|---|---|
| 執行結果 | 結果行的回合數、耗時、花費沒顯示 | session 頁加一行「本輪」摘要 |

## Claude Code 的接口

使用中：`--print`、`--output-format stream-json`、`--verbose`、`--session-id`、`--resume`、`--fork-session`、`--model`、`--effort`、`--permission-mode`、
`--permission-prompts none｜host`、`--permission-prompt-tool`、`--mcp-config`（在視窗裡按允許／拒絕）、`--append-system-prompt`、`--exclude-dynamic-system-prompt-sections`、
`--plugin-dir`、`--add-dir`、`--allowedTools`、`--tools`、`--no-session-persistence`、`--safe-mode`、`--setting-sources`、`--strict-mcp-config`、`--system-prompt`、`--settings`、
`--json-schema`（AI review）、`/usage`、`/skill-doctor`、`agents --json`。

### 值得接，依價值排序

| 接口 | 能做什麼 | 呈現在哪 | 要先確認 |
|---|---|---|---|
| hooks（放進現有的 `--plugin-dir` 外掛） | claude 主動回報停止、通知、要權限；終端機裡的 session 也有狀態 | 側欄狀態、macOS 通知 | `-p` 下外掛的 hooks 會不會跑 |
| `--name` | `/resume` 清單與終端機標題用本程式的標題 | 無畫面變動 | 接續時改名有沒有效 |
| `--json-schema`（AI review 以外） | commit message、PR 標題與內文拿到固定欄位 | 訊息框 | — |
| `--fallback-model` | 模型忙碌時自動換 | 設定頁「背景執行」 | — |
| `--prompt-suggestions` | 建議下一句話 | 輸入框上方的小標籤，點了填入 | 多不多花額度 |
| `--from-pr` | 從 PR 接回當初的對話 | 側欄 MR 標籤的右鍵 | — |
| `--agent`、`--agents`、`--mcp-config` 依 session 選 | 每個 session 選 agent 與 MCP | 輸入區的模型標籤旁 | — |
| `ultrareview` | 雲端多 agent 審查分支 | repo／worktree 頁按鈕 | 費用，按之前要確認 |

每個新旗標都先經 `system::claude::supports`。

### 要先做實驗再決定

`--bg`、`attach`、`logs`、`stop`、`respawn`：Claude Code 自己的背景 session 管理，和本程式的 `run.lock`／`holder.json`／停止流程重疊。
換過去可以刪掉不少核心程式，但「同一段對話只有一個行程寫」會改由 claude 保證，排隊與額度接續也要重做。先在分支上試，不直接換。

`--system-prompt-snapshot`（預設開）：同一段對話重用第一次的系統提示。要量的是它是否讓 `--exclude-dynamic-system-prompt-sections` 不再需要；
另外，改了 `INSTRUCTIONS` 之後舊 session 要到壓縮才會用到新內容。

### 不建議放進核心

`--include-partial-messages`、`--forward-subagent-text`（即時呈現中間過程）違反「只看最後回覆」；要做就做成 extension。
`--cloud`、`--remote-control`、`--chrome` 跟本機管理無關。

## git 沒接到的指令

已接：`worktree add｜list｜remove`、`status`、`diff`（含跟父分支的三點比較）、`add`、`restore --staged`、`rm --cached`、`commit`、`commit --amend`、`log`（含單一檔案）、`blame`、`show`、`check-ignore`、
`fetch`、`pull`（含 `rebase --continue｜--abort`）、`switch`、`branch`（建立、刪除、改名）、`merge`、`merge-tree --write-tree`（合併前先看衝突）、`stash`、`reset --soft`、`revert`、
`rev-parse`、`for-each-ref`（含跟上游的差距）、`show-ref`、`branch --show-current`、`write-tree`、`commit-tree`、`update-ref`。

每個新操作照規定同時有視窗與命令。

| 順位 | 指令 | 功能 | 呈現 | 風險 |
|---|---|---|---|---|
| 1 | `merge-tree --write-tree` 每個 worktree 都算 | 不用打開就知道哪個 worktree 併回去會衝突 | 側欄標記 | 大 repo 要背景跑、要決定何時重算 |
| 2 | `rebase <父分支>` | 子 worktree 接到父分支最新的位置 | worktree 頁按鈕，先預覽 | 改寫歷史；agent 執行中要擋 |
| 3 | `apply --cached` | 只暫存部分區塊 | diff 畫面每塊一個按鈕 | — |
| 3 | `worktree prune｜repair｜lock｜move` | 清掉失效的、搬移 | repo 右鍵 | — |
| 4 | `cherry-pick`、`reset --hard`、`tag` | 改寫與標記 | 歷史列右鍵 | `reset --hard` 先存快照 |

`stash` 堆疊由 repo 的所有 worktree 共用，所以放回與丟掉一律用那一份的 hash 指定，不用「最上面那個」；本程式自己要暫放東西時用快照 ref，不用 stash。
