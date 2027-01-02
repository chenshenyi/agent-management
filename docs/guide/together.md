# session 之間派工與回報

一個 session 可以開別的 session、把工作交給它、等它做完再讀結果；做完的那個可以回報。全部是 agent 自己執行的命令，
每個命令的輸出見[命令列](../cli.md)。每個 claude 都帶著教它這樣做的 `sessions` 技能，直接說「把這幾件事分給幾個 session 平行做」就好。

## 先放行

agent 預設不能這樣做：每次執行都會問你。在設定的「背景執行 → 權限」把要放行的指令一行一個填進「agent 不問就能用的指令」
（`agents.allow`），例如：

```sh
agent-management config set agents.allow send new show list wait "worktree add"
```

- 能填的只有 `send`、`new`、`show`、`list`、`wait`、`tree`、`worktree note`、`worktree status`、`worktree add`、`worktree current`。
- 可以只給某個資料夾：`config --dir <資料夾> set …`。
- agent 不能自己改這個設定。改了之後，下一次啟動 claude 才生效。

## 派工

```sh
agent-management worktree add <repo> <分支> --parent <目前的 worktree>
agent-management new "<任務>" --dir <那個 worktree>
agent-management wait <id> --for 9m
agent-management show <id>
```

- 在 session 裡執行 `new` 時，新的 session 記下是誰開的；要回報給別人用 `--report-to <id>`。
- 任務前面會多一行是誰送的。放行了 `send` 時也寫上做完怎麼回報。
- 資料夾要先信任過，否則會開終端機等你確認。

## 回報與傳話

- `send --to-parent "<文字>"` 送給開它的 session，不必記代號。那個 session 已經移除時結束碼是 3。
- 別的 session 送來的訊息，在對話裡顯示「來自 session「標題」」；`show <id> --turns --json` 的 `from` 是它的代號。
- 對方還在跑時排在後面；在終端機裡開著時，等那裡結束就送。
- `/compact` 這類 `/` 指令要在最前面才有作用，所以不加寄件者那一行。

## 等待

`wait <id>…` 等到任一個到了就結束，最多等 `--for`（預設 100 秒）；時間到還沒到，結束碼是 3，再執行一次就繼續等。

| `--until` | 等到 |
|---|---|
| `idle`（預設） | 沒有在跑：做完、失敗，或停下來等人 |
| `done` | 做完了。失敗不算，會等到時間到 |
| `needs-user` | 在等你：權限確認、計畫，或它提出的核可與提問 |

巡檢用 `list --json --state done,failed`：每筆有 `state_since`（從什麼時候開始是這個狀態）、最後一則回覆的開頭、所在的 worktree 與回報對象。
