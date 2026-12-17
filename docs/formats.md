# 格式（session 版本 2、workspace 版本 1）

## agent 的回報

agent 最後一則訊息裡最後一個 `agent-result` 區塊。規則以附加系統提示詞給 agent（`src/session/report.rs` 的 `INSTRUCTIONS`）。

```agent-result
{"status": "done", "summary": "…", "changes": ["…"], "verification": "…", "questions": [], "next_steps": []}
```

| 鍵 | 型別 | 規則 |
|---|---|---|
| `status` | `done`、`needs_input`、`blocked`、`failed` | 必填 |
| `summary` | 字串 | 必填、不可空白 |
| `changes`、`next_steps` | 字串陣列 | 可省略 |
| `verification` | 字串 | 可省略 |
| `questions` | 字串陣列 | `needs_input` 時不可為空 |

不允許其他鍵。背景執行時格式不對，Stop hook 擋下並要求重寫一次；第二次仍不對就記成「沒有回報」並保留原訊息。
終端機裡格式不對的訊息直接忽略。

## 狀態檔

`<id>` 也是 Claude Code 的 session id。同一個 `sessions/<id>/` 依性質分在三個 XDG 位置：`data`（`session.json`、
`result.json`、`previous.json`、`prompt.txt`、`pending.txt`）、`state`（`exit.json`、`run.lock`、`holder.json`、`run.log`）、
`cache`（`settings*.json`、`open.command`）。

`state` 另有不屬於單一 session 的：`window.json`（版面與搜尋選項）、`window.lock`、`panel/`（給視窗的命令）、
`workspace.lock`、`migrated`（舊資料搬過的記號）。

| 檔案 | 內容 |
|---|---|
| `session.json` | 版本、id、標題、工作目錄、建立時間 |
| `result.json` | 版本、收到時間、回報（或格式錯誤的原因與原訊息） |
| `previous.json` | 上一輪的合格回報；這一輪還沒有合格回報時接在後面顯示 |
| `exit.json` | 背景執行的結束碼 |
| `run.lock`、`holder.json` | 使用中的行程持有鎖；`holder.json` 記模式與 PID |
| `pending.txt` | 等終端機帶給 claude 的第一句話；對話建起來後刪掉 |
| `prompt.txt`、`run.log` | 最近一次的指示、claude 的輸出（失敗時畫面顯示最後 20 行） |
| `settings*.json`、`open.command` | 啟動時帶入的 hook 設定與終端機腳本 |

## 狀態推導

鎖被持有時是「執行中」或「終端機中」；否則看 `result.json` 的 `status`（沒有合格回報是「沒有回報」）；
都沒有時看 `exit.json`：結束碼 0 是「沒有回報」、其他是「失敗」、沒有這個檔是「中斷」；
從沒給過背景任務（沒有 `prompt.txt`）的是「閒置」。

## workspace.json

`data` 底下的 `workspace.json`。worktree 清單以 `git worktree list` 為準，這裡只記 git 沒有的事：

| 鍵 | 內容 |
|---|---|
| `roots` | 匯入的根資料夾 |
| `worktree_directories` | repo → 新 worktree 放的資料夾（絕對、`~/` 開頭，或相對 repo 根目錄） |
| `parents` | 子 worktree 路徑 → 父 worktree 路徑 |

父節點不在畫面上時，子 worktree 顯示在自己的 repo 底下。

## todos.json

`data` 底下的 `todos.json`（版本 1），讀寫時持有 `state` 底下的 `todos.lock`：

| 鍵 | 內容 |
|---|---|
| `lists` | 正規化後的資料夾路徑 → 待辦陣列，新的在後面；空的清單不存 |

每一項：`id`（8 個字元的代號，命令列可以只給開頭）、`text`、`done`、`created_at`（RFC 3339）。
