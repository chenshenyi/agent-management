# 診斷與缺口（2026-12-18）

plugin 的結構另見 [plugins.md](plugins.md)。這裡列的 claude 旗標除非寫「使用中」，都只看過 `claude --help`（2.1.352），沒有實測行為。

## 診斷

### 可以改的

| 項目 | 現況 | 建議 |
|---|---|---|
| `open.diff` 設定 | 設定頁看得到、改得了，沒有程式讀它 | 拿掉，或等 diff plugin 用它 |
| `--permission-prompts` | 每次背景執行都帶，沒像其他新旗標先用 `system::claude::supports` 確認 | 舊版 claude 會整個執行失敗；補檢查 |
| `Store::find` | 給完整 id 也讀全部的 `session.json` | 完整 UUID 走 `Store::get` |
| `conversation_exists`、`find_file` | 每次掃 `projects/` 全部資料夾 | 先試工作目錄換算出的資料夾，找不到再掃 |
| 執行結果 | 結果行的回合數、耗時、用量沒顯示 | session 頁加一行「本輪」摘要 |
| 大規模 | [壓測](../bench/README.md)記載 5000 repo 時每秒更新要 0.50 秒 | 只重讀有變動的 session（看檔案修改時間，或由 hooks 通知） |

效能的兩項改了要跑 `mise run bench`。

## Claude Code 的接口

使用中：`--print`、`--output-format stream-json`、`--verbose`、`--session-id`、`--resume`、`--model`、`--effort`、`--permission-mode`、
`--permission-prompts none`、`--append-system-prompt`、`--exclude-dynamic-system-prompt-sections`、`--plugin-dir`、`--add-dir`、
`--allowedTools`（放行 `todo`）、`--tools ""`、`--no-session-persistence`、`--safe-mode`、`--strict-mcp-config`、`--system-prompt`、`--settings`（查指令清單時關掉 hooks）、
`/usage`、`agents --json`。

### 值得接，依價值排序

| 接口 | 能做什麼 | 呈現在哪 | 要先確認 |
|---|---|---|---|
| `--permission-prompts host` 加 `--input-format stream-json` | 在視窗裡按「允許／拒絕」，不必開終端機 | session 頁，回覆上方的確認卡片；命令 `approve`／`deny` | 控制訊息的格式；背景行程要多一條收答案的通道。用本機假 API 測，不花額度 |
| hooks（放進現有的 `--plugin-dir` 外掛） | claude 主動回報停止、通知、要權限；終端機裡的 session 也有狀態 | 側欄狀態、macOS 通知 | `-p` 下外掛的 hooks 會不會跑 |
| `--fork-session` | 從同一段對話分岔試另一個做法，配新的 worktree | session 右鍵「分岔到新 worktree」 | 換工作目錄後接不接得起來 |
| `--name` | `/resume` 清單與終端機標題用本程式的標題 | 無畫面變動 | 接續時改名有沒有效 |
| `--json-schema` | commit message、PR 標題與內文拿到固定欄位 | 訊息框 | 結果放在哪個欄位 |
| `--fallback-model` | 模型忙碌時自動換 | 設定頁「背景執行」 | — |
| `--prompt-suggestions` | 建議下一句話 | 輸入框上方的小標籤，點了填入 | 多不多花額度 |
| `--from-pr` | 從 PR 接回當初的對話 | 側欄 MR 標籤的右鍵 | — |
| `--agent`、`--agents`、`--mcp-config` | 每個 session 選 agent 與 MCP | 輸入區的模型標籤旁 | — |
| `ultrareview` | 雲端多 agent 審查分支 | repo／worktree 頁按鈕 | 費用，按之前要確認 |
| `mcp list`、`plugin list`、`doctor` | 看目前裝了什麼、環境有沒有問題 | 設定頁一個唯讀區塊 | — |

每個新旗標都先經 `system::claude::supports`。

### 要先做實驗再決定

`--bg`、`attach`、`logs`、`stop`、`respawn`：Claude Code 自己的背景 session 管理，和本程式的 `run.lock`／`holder.json`／停止流程重疊。
換過去可以刪掉不少核心程式，但「同一段對話只有一個行程寫」會改由 claude 保證，排隊與額度接續也要重做。先在分支上試，不直接換。

`--system-prompt-snapshot`（預設開）：同一段對話重用第一次的系統提示。要量的是它是否讓 `--exclude-dynamic-system-prompt-sections` 不再需要；
另外，改了 `INSTRUCTIONS` 之後舊 session 要到壓縮才會用到新內容。

### 不建議放進核心

`--include-partial-messages`、`--forward-subagent-text`（即時呈現中間過程）違反「只看最後回覆」；要做就做成 plugin。
`--cloud`、`--remote-control`、`--chrome` 跟本機管理無關。

## git 沒接到的指令

已接：`worktree add｜list｜remove`、`status`、`diff`、`add`、`restore --staged`、`rm --cached`、`commit`、`log`、`show`、`check-ignore`、
`rev-parse`、`for-each-ref`、`show-ref`、`branch --show-current`、`write-tree`、`commit-tree`、`update-ref`。

每個新操作照規定同時有視窗與命令。

| 順位 | 指令 | 功能 | 呈現 | 風險 |
|---|---|---|---|---|
| 1 | `status --porcelain=v2 --branch` | 領先、落後幾個 commit | 側欄卡片的分支旁 `↑2 ↓1` | 唯讀，成本最低 |
| 1 | `diff <父分支>...HEAD` | 子 worktree 總共改了什麼 | worktree 頁「跟父分支比」 | 唯讀 |
| 1 | `merge-tree --write-tree` | 不動工作目錄，預先知道兩個 worktree 合併會不會衝突 | 側欄標記 | 會寫入無人參照的物件；大 repo 要背景跑 |
| 2 | `merge`、`rebase`（含 `--abort`） | 把子 worktree 併回父分支 | worktree 頁按鈕，先預覽 | agent 執行中要擋 |
| 2 | `fetch`、`pull --ff-only`、`push` | 同步遠端 | Git 分頁上方 | 對外；push 要確認；無 TTY 時認證失敗要有訊息 |
| 2 | `gh pr create`、`gh pr checks`（非 git） | 開 PR、看 CI | Git 分頁與 MR 標籤 | 對外，要確認 |
| 2 | `restore`、`clean` | 捨棄改動 | 改動列右鍵 | 先存快照 ref，做完可還原 |
| 3 | `apply --cached` | 只暫存部分區塊 | diff 畫面每塊一個按鈕 | — |
| 3 | `switch`、`branch -d｜-m` | 切換、刪除、改名分支 | 分支標籤的選單 | 切換在 agent 執行中要擋 |
| 3 | `worktree prune｜repair｜lock｜move` | 清掉失效的、搬移 | repo 右鍵 | — |
| 3 | `log --graph`、`log -- <檔案>`、`blame` | 線圖、檔案歷史 | 歷史區、檔案畫面 | blame 適合放進 editor plugin |
| 4 | `commit --amend`、`revert`、`cherry-pick`、`reset`、`tag` | 改寫與標記 | 歷史列右鍵 | `reset --hard` 先存快照 |

不建議接 `stash`：stash 堆疊由 repo 的所有 worktree 共用，多個 agent 同時跑時會拿到別人的。需要暫放就用快照那種 ref。
