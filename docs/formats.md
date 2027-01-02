# 格式（session 版本 11、workspace 版本 2）

## 結果

不要求 agent 用固定格式回報。畫面一問一頁（使用者送出的訊息與之後的回覆文字），`show` 顯示最後一則 AI 回覆、`show --turns` 列每一問，都直接讀 Claude Code 存在磁碟上的對話紀錄
（`~/.claude/projects/<工作目錄>/<id>.jsonl`，只讀；`crates/features/chat/src/turns/`、`transcripts.rs`）。
附加系統提示詞（`claude.rs` 的 `INSTRUCTIONS`）只請 agent 把最後一則訊息寫成自己讀得懂的總結（做了什麼、怎麼驗證、要使用者回答什麼），
並提醒它有 `todo` 技能。

## 狀態檔

四個 XDG 位置裡本程式自己的資料夾（`agent-management`），啟動時改成只有使用者自己能讀（`0700`）；符號連結不動。還沒建立的，下次啟動才改。

`<id>` 也是 Claude Code 的 session id。同一個 `sessions/<id>/` 依性質分在三個 XDG 位置：`data`（`session.json`、
`queue.json`、`queue.held`、`quiet`、`prompt.txt`、`pending.txt`、`plan.md`、`access.txt`）、`state`（`exit.json`、`seen`、`waiting.json`、`queue.lock`、`run.lock`、`holder.json`、`run.log`、`run.json`、`window`）、
`cache`（`open.command`、`plugin/`、終端機腳本）。

`cache` 另有不屬於單一 session 的 `review-requests.json`（上次查到請你 review 的 MR；GitLab 的名稱是 `gitlab.example.com/group/repo!7`）：`{checked, requests: {"github.com/owner/repo#7": {url, title, directory, since}}, handled: {<MR>: <時間>}}`。
`since` 是開始列在這裡的時間，消失過再出現會換新的；`handled` 是在這裡處理過的，網站的搜尋還沒更新時不再列出來，留一天。

`cache` 的 `forge/` 是 `gh`、`glab` 與 `git ls-remote` 唯讀查詢的原文，一個問題一個 `<雜湊>.json`：`{version, key, at, answer}`（`key` 是 repo 與完整的指令，對不上就當作沒有；`answer` 是 `{"Ok": 原文}`，網站明確說沒有或不給看時是 `{"Err": 原因}`；`at` 是問的時候，Unix 毫秒）。
只有視窗的分頁與側欄的 MR 讀寫它；沒問到的（連不上、沒登入）、log 與合併前的檢查不存。空檔案 `changed` 的修改時間是上一次改網站上的東西的時候，更早查到的都要重查；`<repo 的雜湊>.changed` 是那一個 repo 的，側欄的 MR 只看它。放了 7 天的在開視窗時刪掉，整個資料夾刪掉也沒關係。

`state` 另有不屬於單一 session 的：`window.json`（版面；`tabs` 是使用者改過的分頁 → 要不要露在外面，沒列的照預設；`groups` 是每個分頁由上到下有哪些功能，含停用與移除的，空的照預設；`open` 是展開或收合過的功能；`weights` 是拖過的高度，只看彼此的比例。舊檔的 `tab_order` 讀到就換成一個功能一個分頁的 `groups`）、`search.json`（搜尋分頁的條件：搜尋字、regex、大小寫、取代、進階、結果樹狀）、`git-tab.json`（Git：樹狀、收合的改動分組 `closed`、歷史列所有分支 `all_branches`）、`changes-tab.json`（改動分頁：檔案樹狀）、`hosting.json`（看不出來的自架主機 → 選的是 GitHub 還是 GitLab）、`window.lock`、`panel/`（給視窗的命令）、
`workspace.lock`、`config.lock`（改 `config.toml` 時持有）、`marketplaces.lock`（改市集清單時持有）、`devices.json`、`devices.lock`、`devices/`、`quota.json`（最近一次查到的訂閱額度與查詢時間）、`migrated`（舊資料搬過的記號）、
`watches.json`（session 盯著的 MR）與 `watches.lock`、`watches-check.lock`、
`attention.since`（空檔案，第一次用待處理總覽的時間；更早結束的不算「還沒看」）。

| 檔案 | 內容 |
|---|---|
| `session.json` | 版本、id、標題、工作目錄、建立時間、這個 session 自己的 `model`、`effort`、`permission_mode`、`output_style`（可省略；後兩個是版本 9 加的），`report_to`（開它的 session，版本 10 加的，可省略）；舊版照常讀 |
| `exit.json` | 最近一段怎麼結束的：背景執行的結束碼、被拒絕的動作（`denied`），與被使用者的 hook 擋下的動作（`hooked`：`[{action, reason}]`，不影響狀態；格式版本 11 起）；在終端機裡有新進展時也會寫（結束碼 0，做到一半就關掉的多 `cut: true`）；只規劃時寫好了計畫是 `planned: true` |
| `ask.json`、`answer.json` | 背景執行停著等確認的動作（`id`、`tool`、`detail`、建議的 `rule`）與使用者的回答（`id`、`allow`、以後都允許的 `rule`）；答完或一輪結束就刪掉 |
| `queue.json`、`queue.lock` | 排隊中的訊息（`prompt`、`attachments`；`later: true` 是在終端機接手期間送來的，那裡結束就送，暫停中也送），先送的在前；讀改寫時持有 `queue.lock`。背景執行的行程在一輪成功後接著送，失敗、需要確認或停止時留著 |
| `queue.held` | 空檔案：在終端機接手過，或有一則等終端機帶，排隊中的先暫停，使用者確認後刪掉；佇列空了也會刪 |
| `seen` | 空檔案：修改時間是最後一次看這個 session 結果的時間，比 `exit.json` 新就是看過了 |
| `quiet` | 空檔案：使用者關掉了這個 session 的通知，也不算進待處理的數字 |
| `run.lock`、`holder.json` | 使用中的行程持有鎖；`holder.json` 記模式與 PID，放開鎖之前刪掉（被強制結束的由停止它的一方刪） |
| `plan.md` | 只規劃時寫的最近一份計畫；`exit.json` 有 `planned` 時才是等著看的 |
| `pending.txt` | 終端機要帶哪一則：`queue.json` 裡某一則的全文（含附件清單）。對話紀錄裡多了這一句才把那則從佇列拿掉並刪檔；使用者拿掉、改過或從別處送出時也刪。佇列裡找不到的是舊版留下的任務，沒人在用時接進佇列最前面並暫停 |
| `prompt.txt`、`run.log` | 最近一次的指示、claude 的輸出（失敗時畫面顯示最後 20 行） |
| `open.command` | 終端機腳本 |
| `run.json` | 最近一次 claude 的輸出（`stream-json`，一行一個事件） |
| `window` | 對話用的模型 context 上限有多少 token，每一輪結束時記下；沒有時畫面只顯示用量、不顯示百分比 |
| `waiting.json` | 額度用完、背景行程在等的重置時間（Unix 秒） |

## 狀態推導

鎖被持有時是「執行中」（有 `waiting.json` 是「等額度恢復」、有 `ask.json` 是「等你確認」）或「終端機中」；否則看 `exit.json`：有被拒絕的動作是「需要確認」、有 `cut` 是「中斷」、有 `planned` 是「計畫等你看」、結束碼 0 是「完成」、其他是「失敗」、
沒有這個檔是「中斷」；從沒給過背景任務（沒有 `prompt.txt`）的是「閒置」。
終端機由 `attach` 照顧：視窗關掉時等 claude 真的結束、記下結果才放開鎖。做完沒有看對話紀錄主線最後一筆（`end_turn` 等是做完，停在使用者的訊息或工具呼叫是沒做完）。結果內容不影響狀態。

## workspace.json

`data` 底下的 `workspace.json`。worktree 清單以 `git worktree list` 為準，這裡只記 git 沒有的事：

| 鍵 | 內容 |
|---|---|
| `roots` | 匯入的根資料夾 |
| `parents` | 子 worktree 路徑 → 父 worktree（或別的 repo）的路徑 |
| `order` | 使用者排過的 worktree 路徑；只看同一層之間的先後，沒列到的照原順序接在後面 |
| `notes` | worktree 或 repo 的路徑 → `{text, unread}`：上面的一行備註，與使用者看過了沒 |
| `statuses` | worktree 或 repo 的路徑 → 自訂的狀態（設定 `worktree.statuses` 裡的一個） |

父節點不在畫面上時，子 worktree 顯示在自己的 repo 底下。版本 2 拿掉 `worktree_directories`、加上 `order`；版本 3 加上 `notes`、`statuses`；舊的照常讀。worktree 移除時它的每一項一起拿掉。

巢狀只記在這裡，磁碟上一律平放在 `data` 底下的 `worktrees/`。不做實體巢狀的理由（git 2.54 實測）：

- `.git/worktrees/<名稱>` 是 git 自己的管理資料夾，worktree 放進去，`HEAD`、`index` 等會變成未追蹤的檔案。
- worktree 放在另一個 worktree 裡（同 repo 或不同 repo）git 都接受，但外層會看到未追蹤的資料夾；排除之後，
  `git worktree remove` 外層會不警告地連內層一起刪，包括內層未 commit 的改動（所以 `worktree::remove` 先檢查裡面有沒有別的 worktree，有就拒絕）。搬動外層則要在每個 repo 各自 `worktree repair`。
- 對話照工作目錄存，搬動資料夾就接不起來。

## allowed.json

`data` 底下的 `allowed.json`（版本 1），讀寫時持有 `state` 底下的 `allowed.lock`。`folders` 是資料夾（git repo 是主要 checkout）→ 規則陣列，寫法照 Claude Code 的權限規則。
啟動 claude 時跟輸出風格、使用者在 `extra_args` 自己寫的 `--settings` 合成一份帶進去。讀不懂時當作沒有規則（照樣會問），也不會被蓋掉。

## claude-code.json、sign-in.json

`data` 底下的 `claude-code.json`（版本 1），讀寫時持有 `state` 底下的 `claude-code.lock`：`skills` 與 `servers` 是在本程式停用的技能與 MCP 伺服器名稱。
啟動 claude 時換成 `--settings` 的 `skillOverrides`（`{"<技能>": "off"}`）與 `deniedMcpServers`（`[{"serverName": …}]`），跟上面的合成一份。讀不懂時當作沒有停用。

`state` 底下的 `sign-in.json` 是上次查到的登入狀態：`checked`（Unix 秒）、`signed_in`、`method`、`plan`、`expires`。待處理的提醒只看它，不執行 claude。

## Claude Code 的信任紀錄

`~/.claude.json`（設了 `CLAUDE_CONFIG_DIR` 就在那裡面）是 Claude Code 的檔案，本程式只看 `projects.<路徑>.hasTrustDialogAccepted`，也只在使用者看過內容、按下確認後把它寫成 `true`（`actions/session/trust.rs`）。

- 路徑是主要 checkout（bare repo 是它的資料夾、submodule 是它自己），一般資料夾是資料夾自己。家目錄與它的上層拒絕：Claude Code 不記，寫了還會連帶信任底下所有的一般資料夾。
- 只換那個欄位的位元組，其他不重新排版。寫的時候照 Claude Code 的做法鎖 `<檔案>.lock`（一個資料夾），用同一個資料夾裡的暫存檔換上，權限不變；是符號連結就寫它指到的檔案，鎖仍在連結旁邊。
- 等不到鎖、格式不是預期的樣子、或讀完之後內容變了，就不寫。錯誤訊息不帶檔案內容。

## todos.json

`data` 底下的 `todos.json`（版本 4；之前的檔案照常讀，缺的欄位用預設），讀寫時持有 `state` 底下的 `todos.lock`：

| 鍵 | 內容 |
|---|---|
| `lists` | 正規化後的資料夾路徑 → 待辦陣列，新的在後面；空的清單不存 |

每一項：`id`（8 個字元的代號，命令列可以只給開頭）、`text`、`done`、`created_at`（RFC 3339）、
`kind`（`todo`、`decision`、`review`、`running`）、`parent`（上一層的代號，可省略）、`session`（記下它的 session，使用者自己加的沒有）、
`owner`（`user` 是只有使用者能做，省略是 agent）、`wait`（在等的才有：`kind` 是 `user`、`others`、`system`，`what`、`link` 與寫的當下認得出的核可卡片代號 `cards`）。
`cards` 都回答過的，讀取時當作沒有在等，檔案裡照舊。移除一項時它的子項目往上接。

## quick.json

`data` 底下的 `quick.json`（版本 4），讀寫時持有 `state` 底下的 `quick.lock`。`commands` 是快速指令的陣列：

| 鍵 | 內容 |
|---|---|
| `id`、`name` | 8 個字元的代號、名稱 |
| `directory` | 所屬的資料夾：排程在這裡執行，底下的資料夾也列得出來 |
| `job` | `type` 是 `terminal`（`command`、`close`）、`background`（`command`、`timeout_seconds`、`retries`、`parallel`、`notify`：`never`、`failure`）或 `prompt`（`prompt`、`session`：`new`、`top`，固定送給一個時是 `{"id": "<session id>"}`） |
| `schedule` | cron 五欄（`0 9 * * 1-5`）或 `30m`／`2h`／`1d`；沒有排程就省略 |
| `anchor` | 下一次從這個時間（Unix 秒）往後算；觸發時先往前推進才執行，兩個視窗同時開著也只跑一次 |
| `catch_up`、`paused`、`problem` | 錯過時補跑、暫停中、上次排程沒能開始的原因 |
| `launch` | 版本 4 起：使用者核可過、在視窗關著時也跑的內容（`name`、`directory`、`job`、`schedule`、`catch_up`、`only_if`）；跟現在的（不看 `name`）不一樣就不跑。沒有就省略 |
| `only_if`、`skipped` | 排程前的檢查指令（沒有就省略）；上次因檢查沒過而跳過時的 `{at, code}`（Unix 秒、結束碼） |

`deleted` 是近期刪除的陣列，欄位相同，多一個 `deleted`（刪除時間，Unix 秒）；超過 30 天或使用者清空的連執行紀錄一起清掉。
`ticked` 是上次在視窗新增時勾了哪些（`close`、`parallel`、`notify`、`queue`、`reuse`，都是布林值），新增的表單照它勾；只更新新增的那個種類的，沒有就是都沒勾。排程與補跑不記。
版本 1 到 3 的檔案照讀；版本 1 的 `09:00` 這類排程讀成 cron，`notify` 的 `always` 當成 `failure`，`everywhere` 不再使用。

排定的時間過了 5 分鐘以上才輪到（視窗沒開、電腦睡著）算錯過。

核可過的另外放一個 `~/Library/LaunchAgents/io.github.agent-management.quick.<代號>.plist`（macOS 只認這個位置，見 `actions/quick/launch.rs`）：
每 60 秒執行一次 `quick due --only <代號>`，帶著四個 XDG 位置，不寫要跑什麼。指令改了、刪了、取消了就拿掉；到了沒有照樣看 `anchor`，跟開著的視窗不會重複跑。

背景執行每次一個資料夾 `state` 的 `quick/<代號>/<開始時間，奈秒>/`，留最近 10 次（AI review 也存在這裡，代號是 `ai-review-` 加上 repo 路徑的雜湊，看打開著的 MR 時是 MR 名稱的雜湊）：`job.json`（這一次跑什麼）、`output.log`、
`run.lock`（照顧它的行程持有）、`stop`（有這個檔就停）、`waiting`（排進佇列而且還沒輪到）、`result.json`（`{"exit": 結束碼}`、`"timed_out"`、`"stopped"`）。
鎖被持有是「執行中」（有 `waiting` 是「等待輪到」），沒有鎖也沒有結果是「中斷」。

## 佇列

`state` 的 `heavy/`。沒有常駐的排程行程：每個指令有一個行程照顧（`heavy keep`；快速指令是它原本的 `quick keep`），每 0.2 秒看一次，
自己是第一個在等的、有空位、沒有暫停時就開始。

| 檔案 | 內容 |
|---|---|
| `queue.json` | `paused`、`parallel`（一次跑幾個，預設 1）；讀寫時持有 `rules.lock` |
| `queue.lock` | 加入、開始、清除時持有。加入的一方等到照顧的行程起好才放開 |
| `commands/<加入時間，奈秒>-<代號>/` | 一個指令，照名稱排就是順序；已結束的留最近 30 個 |

每個指令的資料夾：`command.json`（`command`、`directory`、`origin`：`person`、`{"session": id}` 或 `{"quick": 代號}` 或 `{"card": 驗收卡片代號}`、`log`：輸出在別處時的路徑、`timeout_seconds`：`heavy run --timeout` 給的，從輪到起算，可省略；
還沒有行程照顧時叫 `command.partial`）、`run.lock`（照顧它的行程持有）、`started`（輪到時建立）、`output.log`、`stop`（有這個檔就停）、`result.json`（同上一節）。
加入時間是資料夾名稱的開頭，開始與結束時間是 `started` 與 `result.json` 的修改時間。環境變數可能有密鑰，不記；照顧它的行程直接繼承。

鎖被持有是「執行中」（沒有 `started` 是「等待輪到」），沒有鎖也沒有結果是「中斷」，不佔位置。還沒輪到就停掉的不留紀錄。
佇列執行的指令帶環境變數 `AGENT_MANAGEMENT_HEAVY`（自己的代號）：它裡面又呼叫 `heavy run` 時直接執行，否則會永遠等自己。

## approvals.json

`data` 底下的 `approvals.json`（版本 13），讀寫時持有 `state` 底下的 `approvals.lock`。`items` 是陣列，新的在後面：

| 鍵 | 內容 |
|---|---|
| `id`、`kind` | 8 個字元的代號、分類（`github:pr`，全部在 `model/approval/kind.rs`） |
| `directory`、`repository` | 提出時的資料夾（送出時在這裡執行）；它是放在別處的 worktree 時，主要 repo 的位置 |
| `session` | 提出它的 session（啟動 claude 時的環境變數 `AGENT_MANAGEMENT_SESSION`） |
| `content` | `title`、`body`、`target`、`branch`、`base`、`commit`、`project`、`issue_type`、`status`、`file`、`line`、`draft`、`squash`；用不到的省略。整份 review（`github:submit-review`，版本 7 起也有 `gitlab:submit-review`，版本 2 起）另有 `verdict`（`comment`、`approve`、`request-changes`）、`repository`（`github.com/<owner>/<repo>`）與 `comments`：`[{path, line, start, removed, body}]`，`line` 是最後一行、`start` 是一段的第一行，`commit` 是看過的那一版。`schedule:launch`（版本 8 起）的 `target` 是快速指令的代號、`quick` 是提出時的內容（同 `quick.json` 的 `launch`），核可時跟現在的不一樣就不放。驗收（`acceptance:*`，版本 3 起）可以有 `images`（檔名，檔案在 `data` 底下的 `approval-images/<id>/`，旁邊是卡片畫的縮圖 `*.thumbnail.png`）。`acceptance:ios`、`acceptance:android` 的 `target` 是「在裝置上打開」要啟動的 App 代號或網址；`acceptance:real-device` 的 `target` 是在實機上怎麼打開（一行，必填）。提問（`question:ask`，版本 4 起）有 `options`（選項的字）、`multi`、`recommend`（從 1 起算）；提問、驗收、提案可以有 `links`：`[{label, url}]`。版本 5 起：`question:checklist`（`options` 是每一項，`multi` 一律是 `true`）；提問的 `details`（第幾個選項 → 說明）；`parts`：`[{title, body, options}]`，驗收的子項目（`body` 是怎麼試）或提問的小題（`options` 空的用寫的），有 `parts` 就沒有 `options`。版本 7 起：`comments` 可以有 `other`（沒改過的行在改之前的行號）、`old_path`（改名前的路徑）；改留言（`*:edit-comment`）有 `comment`（哪一則，代號同 `reviews.json`）與 `before`（開始編輯時的內容）。版本 9 起：任何分類可以有 `tags`（最多 5 個、每個最多 30 字）；驗收可以有 `run`（使用者按了才跑的指令，提出後不能改）、`run_name`（按鈕上的字）、`run_timeout`（最多幾秒，省略是 1800）。每次執行的記錄在 `state` 的 `quick/acceptance-<代號>/`，格式同快速指令（排進佇列的輪到時多一個 `started`），卡片拿掉時一起刪。版本 10 起：`*:issue` 可以有 `labels`（網站上的標籤）與 `milestone`（名稱）；`*:issue-reopen`、`*:milestone`、`*:milestone-close`、`*:milestone-reopen` 是新分類，`*:milestone` 的 `due` 是到期日（`YYYY-MM-DD`），後兩個的 `target` 是里程碑的代號（GitHub 是號碼，GitLab 是 `id`）、`title` 是它的名稱。版本 11 起：`*:issue-edit` 的 `edit` 是要改什麼：`add_labels`、`remove_labels`、`assign`、`unassign`（帳號）與 `milestone`（換成哪一個，空字串是拿掉，省略是不動），沒有的省略。版本 12 起：`github:pr-edit`、`gitlab:mr-edit` 也用 `edit`，另有 `add_reviewers`、`remove_reviewers`、`draft`；這三種的 `edit` 都可以有 `title` 與 `describe`（內文換成卡片的 `body`，`before` 是開始改時的，送出時網站上不一樣就不送）。新分類 `*:reply`、`*:resolve`、`*:unresolve`（`comment` 是哪一串、`title` 是那一串在說什麼）、`*:update-branch`（`commit` 是看到的那一版）、`github:pr-reopen`、`gitlab:mr-reopen`。之後加的分類沒有升版本（舊的程式不認得那張卡片）：`*:auto-merge`、`*:auto-merge-off`、`*:issue-comment-edit`（欄位同 `*:edit-comment`，`comment` 是 `talk:<號碼>` 或 `issue-note:<號碼>`）。對 MR 做的卡片有 `repository`，送到那個 repo。版本 13 起：`*:release-edit`（用 `edit` 的 `title`、`describe`，與 `body`、`before`）、`github:release-publish`（`body` 是使用者看到的說明）、`*:release-upload`、`*:release-delete` 是新分類，`target` 是標籤；上傳的 `files` 是 `[{path, size, hash}]`：真正的完整路徑、位元組數與 `git hash-object` 的結果，送出時跟現在的不一樣就不送 |
| `reply` | 使用者對提問、驗收的回答：`picks`（選了第幾個，從 1 起算）、`comment`、`new_session`（提出它的 session 不在時新開一個）。沒送成時也留著。版本 5 起有 `parts`：`[{verdict, pick, comment}]`，照 `content.parts` 的順序，後面沒回答的可以省略；`verdict` 是 `pass`、`fail`、`skip`；`via`（`review`、`simulator`、`test`）是驗收沒照卡片試、用別的方式確認 |
| `paused` | 暫緩的驗收：`{reason, at}`，`state` 仍是 `pending`，但不算等著使用者 |
| `asked` | 使用者回答提問之前追問過什麼，由舊到新 |
| `replaces`、`replaced_by` | 它取代了哪一張、被哪一張取代（代號） |
| `state` | `pending` → `sending` → `done` 或 `failed`（可以再試）；`rejected`；`replaced`（還沒處理就被新的一張取代）；`resolved`（版本 6 起，提出它的 agent 自己結案，原因在 `note`）。沒通過的驗收重開時留在 `rejected`，只記 `replaced_by`。驗收退回時結果沒交到 session，會回到 `pending`，原因寫在 `note` |
| `created`、`changed` | 提出、最後一次換狀態的時間（Unix 秒） |
| `note`、`url` | 結果、失敗或退回的原因；送出後的網址 |

核可時在鎖裡先改成 `sending` 才送出，兩邊同時按也只送一次。停在 `sending` 超過 15 分鐘當作 `failed`（送的行程已經不在）。
處理過的（`done`、`rejected`、`replaced`、`resolved`）只留最近 2000 項。項目從清單拿掉（移除、清除、超過上限）時，它的圖片一起刪。舊版本的檔案照常讀。

## devices.json

`state` 底下的 `devices.json`（版本 1），讀寫時持有 `state` 底下的 `devices.lock`。`claims` 是陣列：哪個 worktree 用哪台模擬器，每個 worktree 每個平台一台。

| 鍵 | 內容 |
|---|---|
| `worktree` | repo 或 worktree 的根目錄（不在 repo 裡是資料夾）。資料夾不在了的，那台可以給別人用 |
| `platform`、`device` | `ios`／`android`；iOS 的 UDID、Android 的 AVD 名稱 |
| `started` | 本程式開的機，只有這種才會由本程式關；看到它關著就改成 `false` |
| `port` | 本程式開 Android 模擬器時給它的連接埠，關著時省略 |

開機中的那台另外持有 `state` 底下 `devices/<平台>-<代號>.lock`，模擬器的輸出在旁邊的 `.log`。截圖存在 `cache` 底下的 `screenshots/`。

## comments.json

`data` 底下的 `comments.json`（版本 3），讀寫時持有 `state` 底下的 `comments.lock`。意見屬於寫的時候看的那一邊，舊的在前：
`folders` 是 repo 或 worktree 的根目錄（不在 repo 裡是資料夾）→ 意見，程式碼從工作目錄讀；`requests` 是 MR（`github.com/<owner>/<repo>#<號碼>`，GitLab 是 `<主機>/<群組>/<repo>!<號碼>`）→ 意見，程式碼從抓下來的那一版讀（版本 3 起；較舊的檔案沒有，全部在 `folders`）。每一則：

| 鍵 | 內容 |
|---|---|
| `id`、`body`、`created` | 8 個字元的代號、意見、寫下的時間（Unix 秒） |
| `path`、`line`、`code` | 相對根目錄的路徑、第一行的行號、那幾行的內容。顯示與送出時用內容找現在的位置 |
| `around` | 前一行與後一行（沒有是 `null`），同樣的程式碼有好幾處時用來分辨 |
| `removed` | 是被刪掉的行，`line` 是改之前的行號；不是就省略 |
| `state` | `open`（還沒送）、`sent`、`resolved`、`suggested`（AI 建議的，還沒決定要不要留；版本 2 起） |
| `topic` | AI review 找到的：`bugs`、`security`、`cleanup`；自己寫的省略 |
| `head` | 寫在 MR 的哪一版（commit）；`folders` 裡的省略 |
| `card` | 放進了哪一張核可的卡片。卡片退回或移除時變回 `open`；還在等的時候不能改、不能移除 |

## reviews.json

`state` 底下的 `reviews.json`（版本 2），讀寫時持有 `reviews.lock`。都抓得回來，刪掉只會少了「看過了」的勾。`requests` 是 MR 的名稱（同上）→

| 鍵 | 內容 |
|---|---|
| `url`、`title`、`author`、`state`、`branch`、`base`、`mine` | 抓的時候網站上的樣子；`mine` 是使用者自己開的 |
| `head`、`start`、`commit` | MR 的 commit、它從要合併進的分支分出來的地方、兩者之間的改動合成的一個 commit（只在本機，畫面用一般的 commit 檢視顯示它） |
| `comments` | 網站上還沒解決的留言；版本 2 起每一串有 `notes`：`[{id, author, body, mine}]`，`id` 是 `line:`、`talk:`、`review:`（GitHub）或 `note:`（GitLab）加號碼 |
| `viewed` | 看過的檔案 → 當時內容的 blob；內容變了就不算 |
| `folders`、`fetched` | 在哪些 checkout 打開著、什麼時候抓的（Unix 秒） |

抓下來的 commit 由 `refs/agent-management-mr/<MR>/{head,base,view}` 指著，不動分支、index 與工作目錄。在最後一個 checkout 關掉時刪除；
打開別的 MR 時，已經合併或關閉、又沒有還沒送出的意見的也一起清掉。

## watches.json

`state` 底下的 `watches.json`（版本 1），讀寫時持有 `watches.lock`；檢查時另外持有 `watches-check.lock`，好幾個視窗也只有一個去查。
`checked` 是上次檢查的時間（Unix 秒），`sessions` 是 session 的代號 → `{request, url, title, directory, seen, pending}`：
`seen` 是上次看到的樣子（`state`、看過的留言 `notes`、`approved`、`blocked`、檢查失敗的 commit `failed`），`pending` 是查到了但還沒送進 session 的訊息，下次再送。刪掉只會停止盯著。

## bookmarks.json

書籤是市集的 extension，寫在它自己的資料夾（`data` 底下的 `plugins/data/bookmarks/bookmarks.json`，版本 1）。`data` 底下的 `bookmarks.json` 是還內建時的舊檔：
從本程式的市集裝 extension、而它還沒有自己的檔案時拷貝過去；舊檔不刪、之後不再寫，所以舊版 App 與新版的書籤不會同步。每一筆：`id`（8 個字元的代號）、`title`、`address`（完整的 `http(s)://`）、`directory`（正規化後的資料夾路徑）。
繼承在讀的時候算：一個資料夾用得到自己的，加上每一層父層資料夾的。

## commits.json

`data` 底下的 `commits.json`（版本 1），讀寫時持有 `state` 底下的 `commits.lock`。commit 連回做它時的那一問（見 [看改動](guide/review.md#commit-是在哪一問做的)）。
`links` 每一筆：`commit`（完整 hash）、`patch`（`git patch-id --stable`，合併與空的 commit 沒有）、`authored`（作者時間，Unix 秒）、
`session`（代號；`null` 是好幾個 session 都認它，分不出來）、`turn`（第幾問，從 1 起）、`at`（記下的時間）。不存訊息內容、路徑。
最多 5000 筆，超過就丟最舊的。移除 session、worktree 不動它。版本不認得時不顯示任何連結。

背景執行一輪前，session 的狀態資料夾寫 `trace.json`：`worktree`、`before`（HEAD reflog 裡已經有的 commit）、`started`；那一輪結束或被停止時結算並刪掉。
結算時從 `run.json` 的工具呼叫找 git 指令印出的 hash，跟 reflog 新出現的比對。

## pages.json

`data` 底下的 `pages.json`（版本 1），讀寫時持有 `state` 底下的 `pages.lock`。側欄上開著的網頁，先開的在前，每一筆：`id`（8 個字元的代號）、`title`（還沒載入過是空的）、
`address`（完整的網址，空白頁是空的）、`directory`（列在哪個資料夾）。網址照網頁現在的位置記，包含 `?` 後面的部分。移除「網頁」extension 時留著，加回來還在。

## terminals.json

`data` 底下的 `terminals.json`（版本 2），讀寫時持有 `state` 底下的 `terminals.lock`。側欄上開著的終端機，先開的在前，每一筆：`id`（8 個字元的代號）、
`number`（那個資料夾的第幾個）、`title`（裡面的程式設的標題，最多 80 個字；沒設過是空的）、`directory`（開在哪個資料夾）、`session`（在裡面接手的 session，其他的沒有；視窗下次打開時這幾列不留）。輸出與歷史不存。移除「終端機」extension 時留著，加回來還在。

## 網站資料

網頁的 cookie、快取由 WebKit 的 `WKWebsiteDataStore` 存在 `~/Library/WebKit`、`~/Library/HTTPStorages` 與 `~/Library/Caches` 底下以 bundle id 命名的資料夾。
這是唯一不照 XDG 的資料：系統沒有提供換位置的方法。沒有 bundle id 時（直接跑執行檔、測試）改用不落地的，結束就沒了。
Safari 的 cookie 只讀不寫，讀出來直接交給 WebKit，不經過本程式的檔案、記錄或命令列輸出。

## 語言

`config.toml` 的 `[appearance] language` 是 `default`（英文）或語系 extension 的名稱；`[plugins.locales]` 是 extension 名稱 → 語言代號（`en` 是原文），沒列的跟著 App。
下載的翻譯在裝好的 extension 旁邊的 `locales/<代號>.toml`。

`config.toml` 與資料夾設定檔裡不認得的鍵略過，其餘照常生效，改設定時也原樣留著；認得但值的型別不對時，`config.toml` 整份、資料夾設定檔那一層不套用。

## 資料夾設定檔

資料夾裡的 `.agent-management.toml`，格式同 `config.toml`（`plugins` 區段不看）。套用順序：全域 → 由外到內的各層資料夾；
linked worktree 走主要 checkout 的層級，最後是它自己。逐項覆蓋，清單整個換掉，`open.files` 逐副檔名合併。
只套用內容跟 `data` 底下 `trusted-settings.json`（資料夾 → 檔案全文）一模一樣的檔案；改設定與信任時，比對、寫檔與記下整段持有 `state` 底下的 `trusted-settings.lock`。
