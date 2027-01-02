# 命令列

視窗的每個操作都有對應的命令，兩邊呼叫同一個函式。開著的視窗會跟上命令列做的改動（工作區與設定檔看修改時間，
session 狀態每秒重讀）。用 git 直接改的 worktree 要按「重新整理」或 `ui rescan`。

任何命令都可以加 `--json`。結束碼：0 成功、1 失敗、2 用法錯誤、3 目前狀態不允許（什麼都沒改）。

## 對照

| 視窗 | 命令 | `--json` 輸出 |
|---|---|---|
| 加入資料夾／移除 | `root add <路徑>`、`root rm <路徑>`、`root list` | `list`：路徑陣列 |
| 右側欄「MR」分頁（目前分支的 MR、要處理的 MR、其他開啟中的 MR）。`mr` 自己看 repo 在哪一家；`github`、`gitlab` 是指定哪一家的同一組命令 | `mr board [--dir] [--open <號碼>]`、`github board …`、`gitlab board …` | `{branch, current, pending, requests, merged, problems}`；`pending` 是要處理的，每一筆有 `reasons`（`review-requested`、`changes-requested`、`checks-failed`、`unread`、`waiting-for-review`）；`current` 是 `{request, open, base, merged, head, facts, closes, failed: [{name, url, job}], comments: [{url, author, path, line, removed, body}]}`｜null |
| MR 分頁上面切開啟中／已合併／已關閉，與搜尋框（打字先篩手上有的，按 Enter 才在網站上找） | `mr list [--state open｜merged｜closed] [--search <文字>] [--dir]`（`github list`、`gitlab list` 指定哪一家） | `[{reference, title, url, author, note, tone, reasons, updated}]`，最近有動靜的在前，最多 50 個；`note` 是作者，草稿寫「草稿」 |
| 中間欄的 MR 頁：點清單上的 MR 打開；說明、對話、reviewer、標籤、檢查與離合併還差什麼。沒說哪一個是目前分支的 | `mr view [號碼、網址或分支] [--dir]`；在視窗打開是 `ui mr [哪一個] [--dir]` | `{address, url, title, body, author, mine, state, branch, base, head, fork, updated, files, labels, assignees, milestone, reviewers, facts, behind, auto_merge, checks, closes, talks, problems}`；`talks` 每一筆的 `thread`、`reply` 是底下命令用的代號 |
| MR 頁的留言、回覆、標成解決。視窗看過確認框就送出；命令只放進核可，**使用者核可才會送出**（下面三列都一樣） | `mr comment <哪一個> --body｜--body-file`、`mr reply <哪一個> <對話> --body｜--body-file`、`mr resolve <哪一個> <對話> [--undo]` | `{id, kind}` |
| MR 頁改標題、說明、草稿、標籤、指派、reviewer 與里程碑（側欄的那幾列也是） | `mr edit <哪一個> [--title] [--body｜--body-file] [--draft｜--ready] [--add-label]… [--remove-label]… [--add-assignee]… [--remove-assignee]… [--add-reviewer]… [--remove-reviewer]… [--milestone <名稱>｜--no-milestone]` | `{id, kind}` |
| MR 頁的「更新分支…」「關閉 MR…」「重新開啟…」 | `mr update-branch <哪一個>`、`mr close <哪一個>`、`mr reopen <哪一個>` | `{id, kind}` |
| 在「改動」分頁打開一個 MR、換到最新的那一版、列出打開著的、關掉（意見留著） | `review open <號碼或網址> [--dir]`、`review list [--dir]`、`review close <號碼> [--dir]` | `open`、`list` 每一筆：`{mr, title, author, state, url, branch, base, mine, head, start}`；`mr` 是完整的名稱 `github.com/<owner>/<repo>#<號碼>`、`<主機>/<群組>/<repo>!<號碼>` |
| MR 的檔案列（勾「看過了」）與別人的留言、在網頁上開 | `review show <號碼> [--web] [--dir]`、`review viewed <號碼> <檔案或資料夾> [--undo] [--dir]` | `show`：同上再加 `files: [{path, original, status, viewed}]` 與 `comments` |
| 「改動」分頁送出 review 的「只留言」「核准 MR」「要求修改」：還沒送的意見、結論與總評做成一張核可卡片 | `review submit <號碼> [--verdict comment｜approve｜request-changes] [--body｜--body-file <檔案｜->] [--dir]` | `{id, message}`；`id` 是卡片的代號 |
| 整串留言裡的「編輯」：改自己的一則，放進核可 | `review edit-comment <號碼> <留言> --body <文字>｜--body-file <檔案｜-> [--dir]`；留言的代號在 `review show --json` 的 `comments[].notes[].id` | `{id, message}` |
| MR 分頁與 MR 頁的「Merge…」（方式、合併後刪分支）。命令列只提出卡片，你核可才送出 | `approval add github:merge｜gitlab:merge --target <號碼> --commit <commit> [--merge-method merge｜squash｜rebase] [--delete-branch｜--keep-branch]` | 同 `add` |
| 「Merge…」卡片上的「Merge when ready…」（條件都符合之後由網站合併），與之後的「Cancel auto-merge…」 | `mr auto-merge <哪一個> [--merge-method merge｜squash｜rebase] [--delete-branch｜--keep-branch] [--undo] [--dir]`（刪不刪分支只有 GitLab 能選）；同一件事的分類是 `github:auto-merge｜gitlab:auto-merge`、`…:auto-merge-off` | `{id, kind}` |
| MR 分頁與 MR 頁的「Approve…」「Request changes…」「Review…」 | `approval add github:submit-review｜gitlab:submit-review --target <號碼> --commit <commit> --verdict comment｜approve｜request-changes [--body]` | 同 `add` |
| 合併過的 MR 右鍵「Cherry-pick onto the current branch…」「Revert on the current branch…」；只在本機 commit，不推送 | `mr cherry-pick <號碼> [--dir]`、`mr revert <號碼> [--dir]`（`github`、`gitlab` 同） | `{message}` |
| 要處理的 MR 右鍵「在網站上標成已讀」 | `mr read <#12｜!12> [--dir]` | |
| 目前分支的「MR 有新消息就告訴這個 session」；`--check` 立刻檢查全部盯著的 | `mr follow [號碼、網址或分支] [--session <代號>] [--stop] [--check] [--dir]` | |
| MR 分頁的「交給 agent」（失敗的檢查附 log、還沒解決的留言） | `mr send checks｜comments [--only <網址>]… [--session <代號>] [--dir]` | `{message}` |
| MR 分頁的「開 MR…」：自己寫標題與說明。視窗看過確認框就推送分支並開 MR；命令只放進核可，**使用者核可才會送出** | `mr create --title <標題> [--body｜--body-file] [--base <分支>] [--draft] [--dir]` | `{id, kind}` |
| MR 分頁的「開 MR（AI 寫，你核可）」（放進核可，不送出） | `mr draft [--dir]` | `{id, kind, branch, base, title, body}` |
| 側欄卡片的 MR | `github mr [--dir]`、`gitlab mr [--dir]`、`mr latest [--dir]` | `{branch, mr: {number, state, url}｜null}` |
| 右側欄「Issue」分頁：清單（指派給你的在前）、只看指派給我、已關閉、篩選框。主機名稱看不出是哪一家時（自架）在分頁上選，命令用 `--site` | `issue list [--state open｜closed] [--mine] [--search <文字>] [--dir] [--site github｜gitlab]` | `[{reference, number, title, url, open, note, labels, assignees, milestone, author, updated, mine}]` |
| 點一個 issue 在中間欄打開它的頁 | `issue view <號碼> [--dir] [--site …]`；在視窗打開是 `ui issue <號碼> [--dir]` | 清單的一筆再加 `body`、`comments: [{id, author, body, at, mine}]` |
| issue 頁上改自己的一則留言（那一則的「編輯」）。視窗看過確認框就送出；命令只放進核可 | `issue edit-comment <號碼> <留言> --body <文字>｜--body-file <檔案｜-> [--dir] [--site …]`；留言的代號是 `issue view --json` 的 `comments[].id` | `{id, kind}` |
| 分頁的留言、關閉（寫了字會一起留下）、重新開啟、開新的 issue。視窗看過確認框就送出；命令只放進核可，**使用者核可才會送出** | `issue comment <號碼> --body｜--body-file`、`issue close <號碼> [--body]`、`issue reopen <號碼>`、`issue create --title --body｜--body-file [--label <標籤>]… [--milestone <名稱>]`（都收 `[--dir] [--site …]`） | `{id, kind}` |
| 改一個 issue：頁上改標題與內文，鉛筆（或右鍵選單）改標籤、指派與里程碑，只送改到的那幾項。視窗看過確認框就送出；命令只放進核可 | `issue edit <號碼> [--title] [--body｜--body-file] [--add-label <標籤>]… [--remove-label <標籤>]… [--add-assignee <帳號>]… [--remove-assignee <帳號>]… [--milestone <名稱>｜--no-milestone] [--dir] [--site …]` | `{id, kind}` |
| 那裡列出的選項：網站上有的標籤、可以指派的人、開啟中的里程碑 | `issue choices [--dir] [--site …]` | `{labels, people, milestones}`（都是名稱） |
| 分頁的「交給 agent」：內容跟拖進對話的引用一樣；視窗給選到的 session，沒選就新開 | `issue send <號碼> [--session <代號>] [--dir] [--site …]` | `{message}` |
| 右側欄「Pipeline」分頁：目前分支的與最近的 pipeline（GitHub 是 workflow run） | `pipeline list [--dir] [--site …]` | `{branch, current, others}`，每一筆 `{id, reference, name, title, branch, commit, url, status, state, created, seconds}`；`status` 是 `passed`、`failed`、`cancelled`、`skipped`、`manual`、`running`、`waiting`、`unknown` |
| Pipeline 分頁展開一筆的工作 | `pipeline jobs <id> [--dir] [--site …]` | `{jobs: [{id, name, stage, url, status, state, allow_failure, seconds}], partial}` |
| Pipeline 分頁點工作看 log（太長的只有結尾） | `pipeline log <工作 id> [--dir] [--site …]` | `{lines, omitted, error}`；`error` 是第一個錯誤在第幾行（從 1 起）｜null |
| Pipeline 分頁失敗工作的「把 log 交給 agent」 | `pipeline send <工作 id> [--session <代號>] [--dir] [--site …]` | `{message}` |
| Pipeline 分頁的重跑、只重跑失敗的、重跑工作、取消、啟動 manual 工作（視窗按確認就送出；命令列只放進核可，使用者核可才送） | `pipeline rerun <id> [--failed]`、`pipeline rerun-job <工作 id>`、`pipeline cancel <id>`、`pipeline play <工作 id>`（都可加 `[--dir] [--site …]`） | `{id, kind, target, title}`；`id` 是卡片的代號 |
| 右側欄「里程碑」分頁：開啟中或已關閉的里程碑，到期日與進度 | `milestone list [--closed] [--dir] [--site …]` | `[{number, title, url, open, due, description, progress: [關閉的, 全部]｜null}]`（`number` 在 GitLab 是里程碑的 `id`） |
| 展開一個里程碑看它的 issue 與 MR | `milestone view <number> [--dir] [--site …]` | `[{number, title, url, open, request}]`（`request` 是 MR） |
| 新增、關閉、重新開啟里程碑。視窗看過確認框就送出；命令只放進核可，**使用者核可才會送出** | `milestone create --title [--body｜--body-file] [--due <YYYY-MM-DD>]`、`milestone close <number>`、`milestone reopen <number>`（都收 `[--dir] [--site …]`） | `{id, kind}` |
| 右側欄「Release」分頁的清單，點一個在中間欄看說明與附檔 | `release list [--dir] [--site …]`、`release view <標籤>` | `[{tag, title, body, author, at, draft, prerelease, url, assets: [{name, url, size}]}]`；`view` 是其中一筆 |
| 寫 release 時的「列出上個標籤之後的 commit」 | `release notes <標籤> [--dir] [--site …]`（標籤可以還沒建立） | `{since, notes}`（前面沒有標籤時 `since` 是 null） |
| 發 release（視窗看過確認框就送出；命令只放進核可，**使用者核可才會送出**） | `release create <標籤> [--title] [--body｜--body-file] [--draft] [--dir] [--site …]`（`--draft` 只有 GitHub） | `{id, kind}` |
| release 頁上改說明、重新命名（視窗看過確認框就送出；命令只放進核可，**使用者核可才會送出**） | `release edit <標籤> [--title] [--body｜--body-file] [--dir] [--site …]`（只送有改的；提出後說明在網站上被改過就不送） | `{id, kind}` |
| 草稿上的「發布…」（同上） | `release publish <標籤> [--dir] [--site …]`（只有 GitHub 的草稿；提出後說明在網站上被改過就不發） | `{id, kind}` |
| 檔案標題上的「＋」上傳檔案（同上） | `release upload <標籤> <檔案>… [--dir] [--site …]`（最多 20 個；提出後檔案變了、或已經有同名的就不送） | `{id, kind}` |
| release 頁「⋯」的「刪除…」（同上） | `release delete <標籤> [--dir] [--site …]`（標籤留著） | `{id, kind}` |
| 右側欄「通知匣」分頁：GitHub 的未讀通知與 GitLab 的待辦，不分 repo | `inbox list`（有一個網站問不到時，其他的照樣印，最後以失敗結束） | `[{id, repository, kind, reference, title, url, reason, at}]`；`id` 例 `github.com:123`，`kind` 是 `mr`、`issue`、`release`、`commit`、`pipeline`、`discussion`、`other`，`reason` 是網站寫的那個字 |
| 通知匣的「在網站上標成已讀」與一次標很多則（GitLab 是把待辦標成完成） | `inbox read <代號>…`（有一個代號不對就全部不送） | `{message}` |
| 右側欄「標籤」分頁的清單 | `tag list [--dir]` | `[{name, commit, at, subject}]` |
| 標籤分頁的「新標籤」、右鍵「推送」「刪除本機的」「刪除 remote 上的」 | `tag create <名稱> [--from <commit>] [--message <字>] [--push] [--dir]`、`tag push <名稱>`、`tag delete <名稱> [--remote]` | `{message}` |
| 側欄卡片的 ↑↓（跟上游差幾個 commit；卡片上的由市集的 `tracking` extension 顯示） | `git tracking [--dir]` | `{branch, ahead, behind}`（沒有上游是 null） |
| 側欄（搜尋框與篩選按鈕） | `tree [--filter <文字>] [--only repos｜sessions｜todo｜todo:<類型>｜status:<狀態>｜plugin:<名稱>]…`（可重複；待辦的幾項、狀態的幾項、extension 的幾項各自「任一項符合」，不同組之間「都要符合」）；`ui filter [條件…]` 換視窗裡選的篩選 | `{nodes: [{kind, label, path, parent, depth, tag, id, state, status, note}], errors}`（`status`、`note` 是 worktree 或 repo 上的狀態與備註，沒有就省略；`jj` 是用 jj 管理的 repo 旁邊寫的字，其他省略；`parent` 是側欄上一層的路徑，可以是別的 repo；網頁的 `kind` 是 `page`，有 `id`） |
| 快速跳轉（側欄搜尋框旁的放大鏡也有；Cmd+K 找資料夾、repo、worktree、session、網頁、終端機；Cmd+P 找選到的資料夾裡的檔案） | `jump <字>…`、`jump <字>… --files [--dir]`；打開視窗裡的是 `ui jump places｜files` | `[{kind, target, title, in}]`（`target` 是路徑、session id，`kind` 是 `page` 時是 `web show` 用的代號）；`--files` 是路徑陣列 |
| 搜尋對話（Shift+Cmd+F） | `chats <文字> [-n <筆數>]`；打開視窗裡的是 `ui jump chats` | `{chats: [{id, directory, title, turn, who, modified, before, found, after}], truncated}`（`turn` 從 1 起；`who` 是 `user`、`agent`） |
| 開 session | `new [任務] --dir <資料夾> [--title] [--terminal] [--attach <檔案>…] [--refer <種類:代號>…] [--report-to <id>]`（由別的 session 執行時，預設回報給它） | `{id, directory, launch}` |
| session 頁 | `list [--dir <資料夾>] [--state <狀態,…>]`、`show <id>`、`show <id> --turns｜--turn <N>`（每一問與回覆：`[{turn, at, question, replies, from, refs}]`，`from` 是送來的 session） | `{id, title, state, state_since, directory, worktree, created_at, report_to, last_reply}`；`last_reply` 是對話裡最後一則 AI 回覆，`list` 只給前 200 字；`show` 另有 `log` |
| （腳本與 agent 等 session） | `wait <id>… [--for 100s] [--until idle｜done｜needs-user]`（任一個到了就結束；時間到是 3） | 同 `show`，沒有 `log` |
| 回答背景執行的權限確認（session 頁的確認卡片；`--always` 是「這個資料夾以後都允許」，不寫規則就用建議的） | `approve <id> [--always [規則]]`、`deny <id>`（Claude Code 裡執行的指令不能用） | |
| 設定的「可以直接做的事」（`allowed` extension）：列出、加、刪規則 | `allowed list`、`allowed add <規則> [--dir]`（Claude Code 裡執行的指令不能用）、`allowed rm <規則> [--dir]` | `{<資料夾>: [規則]}` |
| 只規劃時寫好的計畫，與「照這個做」 | `plan <id>`、`plan <id> --approve`（後者在 Claude Code 裡不能用） | 計畫全文；`--approve` 是 `{id, launch}` |
| 回覆；agent 回報給開它的 session | `send <id> <任務> [--attach <檔案>…] [--refer <種類:代號>…]`、`send --to-parent <文字>` | `{id, launch}`（`launch` 是 `background`、`queued`、`untrusted`）；附件以絕對路徑接在任務後面 |
| 送出時加的完成條件、目標卡片與「放棄目標」（`goal` extension） | `goal <id>`、`goal <id> <條件> [--message <先送的訊息>]`、`goal <id> --clear`（執行中會先停） | `{condition, rounds, met, reason}` 或 null；設定是 `{id, launch}` |
| 旁問（`aside` extension；用一次額度） | `aside <id> <問題>` | 答案的文字 |
| session 右鍵「分支對話…」（`branch` extension） | `branch <id> [--title <標題>] [--worktree <分支> [--with-changes]]`（`--with-changes` 把未 commit 的改動也複製到新 worktree） | `{id, title, directory}` |
| 執行中送出的訊息排隊：編輯、拿掉或合併幾則、換順序（省略 `--before` 是移到最後）、打斷正在跑的並馬上送某一則（右鍵選單）、照這個順序接著送（在終端機接手後暫停的也是用它放行） | `queue <id> [--edit <n> --text <文字>] [--remove <n,…>] [--merge <n,…>] [--move <n,…> [--before <n>]] [--now <n>] [--run]` | `{id, queued: [{prompt, attachments}], held}`（`held` 是暫停中） |
| 排隊清單展開、收成一行 | `ui queue [--collapse]` | |
| 在終端機查看／停止（開在終端機的也能結束，等於「結束終端機，在這裡接手」）／移除（連同快照；一次可以好幾個，在跑的要加 `--stop`） | `open <id> [--stop]`、`stop <id>`、`rm <id>… [--stop]` | `rm`：`{removed, problems: [{id, title, reason}]}`，有沒移除成功的結束碼 3 |
| 點背景任務的一列，在中間欄看它的內容 | `tasks <id> <任務>`；`ui task <任務>` 在視窗打開選到的 session 的那一個 | `{id, kind, description, state, doing, instructions, content, cut}`（`state` 是 `running`、`succeeded`、`failed`、`stopped`、`gone`＝不在跑了但沒寫結果；`instructions`、`content` 找不到時是 null；`cut` 是只有結尾） |
| session 頁的「背景 N 個」（側欄的 `+N`；`tasks` extension） | `tasks <id>`；`ui tasks [--collapse]` 展開、收成一行 | `[{id, kind, description, doing, started}]`（`kind` 是 `command`、`agent`；`started` 是 Unix 秒） |
| 輸入框旁的 context 用量；點開看各類占多少 | `context <id> [--details]`；`ui context` 打開對話框 | `{used, window, percent}`（`window`、`percent` 可能是 null）；`--details` 是 `{model, used, window, categories: [{name, tokens}]}` |
| context 對話框的「壓縮」（用一次額度） | `compact <id> [要保留什麼]` | `{id, launch}` |
| session 右鍵「把對話存成 Markdown…」；訊息、回覆與程式碼區塊的複製鈕（命令列用 `show <id>` 取得回覆） | `export <id> [--output <新檔案>]` | markdown 全文；`--output` 是存好的路徑 |
| 從斷掉的地方接著做（狀態是「中斷」時） | `continue <id>` | `{id, launch}` |
| 歷史對話：接續、刪除（移到垃圾桶，側欄裡的連紀錄一起移除）；「顯示更多」是 `-n` 給大一點 | `history [--dir] [-n]`、`adopt <id> [--dir] [--title]`、`forget <id>… [--dir] [--stop]` | `history`：`[{id, title, preview, modified, managed}]`；`adopt`：`{id, title}`；`forget`：同 `rm` |
| 改 session 標題（側欄右鍵「重新命名」） | `rename <id> <標題>` | `{id, title}` |
| 每次送出訊息前的快照（git 裡的 `refs/agent-management/<id>/`）與每一回合的改動；有改動的回合給 commit，用 `git show <hash>` 看 | `snapshots <id>` | `[{number, changes, title, message, at, when}]` |
| 快照旁的「還原到這則訊息之前」：不帶 `--apply` 只列出會變的檔案 | `restore <id> <number> [--apply]` | `{title, files: [{path, change}], restored}`（`change` 是 `changed`、`returned`、`deleted`） |
| 這個 session 自己的模型、effort、權限模式與輸出風格（輸入區的模型標籤；空字串清掉、改回設定；不帶旗標只列出；Claude Code 裡執行的指令不能改 `--mode`） | `options <id> [--model <名稱>] [--effort <等級>] [--mode <權限模式>] [--style <輸出風格>]` | `{id, model, effort, mode, own_model, own_effort, own_mode, style}` |
| 新增 worktree | `worktree add <repo> <分支> [--base] [--parent]` | `{path, notes}`（`notes` 是準備步驟沒做到的事） |
| 設定「Worktree」分頁的「清理」（`worktree-clean` extension）：列出已合併、沒有未 commit 改動、一段時間沒動過的，移除選到的 | `worktree clean [--days <n>] [--dir <資料夾>]`、`worktree clean <路徑>… --apply` | `[{path, branch, into, active, lines}]`；移除是 `{removed, problems}`，有沒移除成功的結束碼 3 |
| worktree 頁的準備步驟：看指令跑得怎麼樣、再跑一次、停止 | `worktree setup <路徑> [--run｜--stop]` | `{state, log, notes}`；沒跑過時 `state` 是 `null` |
| （agent 用：自己在哪個 worktree） | `worktree current [--dir]` | `{path, parent}`（`parent` 是側欄上一層；repo 本身是 `null`）；不在 git repo 裡時失敗 |
| 側欄右鍵「備註…」「把備註標成未讀」「清除備註」；點卡片是看過 | `worktree note <路徑> [文字] [--unread]｜--unread｜--read｜--clear`（只給路徑是看） | `{text, unread}`｜null |
| 側欄右鍵「狀態…」 | `worktree status <路徑> [狀態]｜--clear`（只給路徑是看；狀態要列在設定 `worktree.statuses`） | `{status, available}` |
| 「掛在」；在側欄拖曳 worktree 換位置 | `worktree parent <worktree> [--under <worktree｜repo>｜--before <worktree>｜--after <worktree>]`（都不帶是回到自己的 repo） | |
| 移除 worktree | `worktree rm <路徑> [--apply] [--force]` | `{lines, dirty, applied}` |
| 開啟資料夾 | `folder <路徑>` | |
| 側欄右鍵「複製路徑」 | `copy-path <路徑>` | `{path}`（完整路徑，已放進剪貼簿） |
| 用設定的終端機 App 開啟資料夾 | `terminal [路徑]` | 單純的 shell，不是 session；省略路徑用目前的資料夾 |
| 側欄的終端機：列出、換到、開（標題列的 terminal）、關 | `shell list`、`shell new [--dir]`、`shell show｜close [代號]`（沒指定資料夾是視窗選到的；`show` 是上次看的，`close` 是正在看的，還有程式在跑時在視窗裡問） | `[{id, title, directory}]`；沒有替使用者打字的命令 |
| 右側欄「文件」 | `files [資料夾] [--changed] [--filter 字] [--expand 子資料夾]` | `{entries: [{path, depth, directory, status}], truncated}` |
| 文件分頁右鍵：新增檔案／資料夾、重新命名、移到垃圾桶 | `file new｜mkdir <路徑> [--dir]`、`file mv <原> <新>`、`file rm <路徑>`（路徑相對 `--dir`，不跑出去、不蓋掉） | `{path}` |
| 檔案畫面的逐行意見：點行號寫、改、標成解決、移除、清掉已解決的 | `comment list｜add <檔案> <行或 12-14> <文字> [--removed]｜edit <代號> <文字>｜resolve <代號> [--undo]｜rm <代號>｜clear [--mr <號碼>] [--dir]`；帶 `--mr` 是打開著的那個 MR 的意見，不帶是資料夾裡檔案的 | `list`：`[{id, path, line, last, removed, code, body, state, topic}]`；`add`：`{id}` |
| 意見清單的「送給 agent」「當成 MR review…」（後者把目前分支 MR 的整份 review 放進核可，不送出） | `comment send [代號]… [--session <代號>] [--mr <號碼>] [--dir]`、`comment review [代號]… [--dir]` | `{message}` |
| 意見清單的「留下建議」「丟掉建議」 | `comment accept｜dismiss [代號]… [--mr <號碼>] [--dir]`（沒給代號是全部） | `{message}` |
| Git、MR 分頁與「改動」分頁的 MR 的「讓 AI review」，用額度 | `comment ai start｜run bugs｜security｜cleanup [--level low｜medium｜high] [--base <目前分支的 MR 要合併進的分支>｜--mr <號碼>] [--dir]`（`start` 在背景、`run` 等它做完；`--mr` 是打開著的那個 MR）、`comment ai stop｜status [--mr <號碼>] [--dir]` | `run`：`{message}`；`status`：`{state, started, message}`｜null，`state` 同快速指令 |
| 意見清單展開、收成一行；SVG、Markdown 與 CSV 檔、mermaid 圖的「看原始碼」「看圖」「看預覽」「看表格」 | `ui comments [--collapse]`、`ui source [--off]` | |
| CSV 檔的表格：看、改一格、增減列與欄（馬上寫進檔案） | `csv show <檔案> [--find <字>] [--sort <欄位>] [--desc] [--page N]`、`csv set <檔案> <列> <欄位> <值>`（列 0 是標題）、`csv add-row <檔案> [值…] [--after <列>]`、`csv remove-row <檔案> <列>`、`csv add-column <檔案> <名稱> --after <欄位>`、`csv remove-column <檔案> <欄位>`（欄位是名稱，或從 1 起算的第幾欄） | `show`：`{columns: [{name, type, editable}], rows: [{row, cells}], total, offset, editable}`；其他：`{saved}` |
| SQLite 資料庫的表格：換表、看、改一格、設成 NULL、增減列（馬上寫進檔案） | `db tables <檔案>`、`db show <檔案> <表> [--find <字>] [--sort <欄位>] [--desc] [--page N]`、`db set <檔案> <表> <列> <欄位> <值>｜--null`、`db add-row <檔案> <表> [欄位=值…]`、`db remove-row <檔案> <表> <列>`（列是 `show` 的第一欄） | `tables`：`[{name, view}]`；`show` 同 `csv show`，太長的格子是 `{text, truncated}`、二進位是 `{bytes}`；`add-row`：`{row}`；其他：`{saved}` |
| 在檔案畫面改文字檔：開始、儲存、放棄改動、找字（同樣的字再找一次是下一處；看 pipeline log 時找的是 log） | `ui edit [start｜save｜discard｜find <字>]`；不經過視窗直接寫：`file write <路徑> [--dir]`（內容從 stdin 給，只改已經有的檔案） | `file write`：`{path}` |
| 開著的表格換表、找、排序、換頁 | `ui table [--name <表>] [--find <字>] [--sort <欄位>] [--desc] [--page N]` | |
| 右側欄「待辦」 | `todo list [--kind <類型>]… [--waiting user｜others｜system]… [--open｜--done] [--below]｜add <字> [--parent <代號>] [--kind <類型>] [等待]｜set <代號> [等待]｜kind <代號> <類型>｜done <代號> [--undo｜--tell [--new-session]]｜rm <代號>｜clear [--below] [--dir]`（`[等待]` 是 `--wait user｜others｜system｜none`、`--what <等什麼>`、`--link <網址>`、`--owner agent｜user`；`--tell` 標成完成並請記下它的 session 接著做，agent 不能用；`--below` 連底下的資料夾與 worktree，跟分頁看到的一樣；分頁的標籤「未完成」是 `--open`、「等你」是 `--waiting user`、「AI 在做」是 `--open --kind running`、「已完成」是 `--done`，漏斗選單是其餘的 `--kind` 與 `--waiting`） | `list`：`[{id, text, done, created_at, kind, parent, depth, session, waiting, owner, wait}]`（`waiting` 是在等誰，`wait` 是 `{kind, what, link}`）；`done --tell` 是 `{told}`，`--below` 多 `directory` |
| 右側欄「快速指令」：新增、編輯、執行、停止、暫停排程、視窗關著時也跑、複製到別的資料夾、刪除、近期刪除與清空 | `quick list [--all] [--deleted] [--dir]`、`quick add｜set <代號> --terminal <指令> [--close]｜--background <指令> [--timeout 10m] [--retries N] [--parallel] [--notify never｜failure] [--queue]｜--prompt <內容> [--session new｜top｜<session id>]`（共用 `[--name] [--schedule <排程>] [--catch-up] [--only-if <檢查指令>] [--dir]`；`set` 整個換掉）、`quick run｜stop｜log｜restore <代號>`、`quick copy <代號> <資料夾>`、`quick rm <代號> [--forever]`、`quick empty [--all] [--dir]`（清空近期刪除）、`quick pause <代號> [--off]`、`quick launch <代號>`（提出「視窗關著時也跑」的核可卡片，核可才放；`--off` 拿掉）、`quick due`（跑到時間的排程，視窗開著時會自己做） | `list`：`[{id, name, directory, job, schedule, catch_up, only_if, skipped, paused, next, state, problem, launch}]`，`launch` 是 `off`、`waiting`（等你核可）、`on`、`stale`（要再核可）；`quick launch`：`{id, message}`，`id` 是卡片的代號；`log`：`{state, started, directory, log, output}`；`state` 是 `waiting`（在佇列裡）、`running`、`succeeded`、`failed`、`timed_out`、`stopped`、`interrupted`；`due`：`[{name, ok, message}]` |
| 右側欄「清理」：列出開發產物與快取（`--dir` 沒給是目前的資料夾）、移到垃圾桶。帶路徑不帶 `--apply` 只檢查能不能移；清單列不出來的路徑一律拒絕 | `cleanup [--dir <資料夾>｜--all｜--home]`、`cleanup <路徑>… [--apply]` | `[{path, branch, items: [{path, bytes, used, active, recognized, reason, repository, shared, offered, suggested}], small, working, problem}]`（用戶資料夾的 `path` 是 `null`，`used` 是裡面最新的檔案、`active` 是專案最後一次有動靜，都是 Unix 秒）；帶路徑是 `{items: [{path, bytes}], problems, applied}`，一個都不能移時結束碼 3 |
| 右側欄「佇列」：看、停止或移出佇列、清除已結束、暫停、一次幾個（排進去是快速指令勾「排隊執行」） | `heavy list`、`heavy run --no-wait [--dir] -- <指令>`、`heavy log｜stop <代號>`、`heavy clear`、`heavy pause [--off]`、`heavy parallel <個數>` | `list`：`{parallel, paused, tasks: [{id, command, directory, state, waited_seconds, ran_seconds}]}`（不知道的是 `null`）；`state` 是 `waiting`、`running`、`succeeded`、`failed`、`timed_out`（`--timeout` 或快速指令的逾時）、`stopped`、`interrupted`；`log`：`{id, state, output}` |
| （agent 排指令並等結果） | `heavy run [--for 100s] [--timeout 30m] [--lines 200] [--dir] -- <指令>`（`--for` 是等多久，`--timeout` 是最多跑多久）、`heavy wait <代號> [--for] [--lines]`（指令失敗是 1，時間到還沒做完是 3） | `{id, state, label, output, waited_seconds, ran_seconds}` |
| 側欄的網頁：列出、換到、打開、開空白頁、關閉；中間區的上下頁、重新載入、用瀏覽器開啟、清除網站資料 | `web list`、`web show｜close [代號]`、`web open <網址> [--dir｜--browser]`、`web new [--dir]`、`web back｜forward｜reload｜browser｜clear`（沒指定代號：`show` 是最近看的，`close` 是正在看的；沒指定 `--dir` 是視窗選到的資料夾；`clear` 只在視窗裡問，按了才刪） | `list`：`[{id, title, address, directory}]` |
| 右側欄「書籤」：看、新增、編輯、搬到別的資料夾、移除、打開 | `bookmark list [--all｜--dir]`、`bookmark add <網址> [--title] [--dir]`、`bookmark edit <代號> [--title] [--address]`、`bookmark move <代號> <資料夾>`、`bookmark rm <代號>`、`bookmark open <代號> [--browser]`（市集的 `bookmarks` extension 加的命令） | `list`：`[{id, title, address, directory}]`（自己的在前，再往上層）；`add`、`edit`、`move`：同上的一筆 |
| 網頁的「從 Safari 匯入 cookie…」 | `cookies import [網站]…`（只打開對話框並填好網站，要在視窗裡按下才會讀） | |
| 右側欄「核可」：看、核可並送出、退回、改字、從清單移除、清除已處理 | `approval list [--all] [--kind <分類>]… [--tag <標籤>]… [--dir]`、`approval show｜rm <代號>`、`approval approve <代號> [--comment <字>] [--new-session] [--via review｜simulator｜test]`、`approval answer <代號> [--pick <第幾個>]… [--item <第幾題=第幾個或文字>]… [--comment <字>] [--new-session]｜--ask <追問>`、`approval check <代號> <第幾項> pass｜fail｜skip [--comment <字>]`、`approval pause <代號> [--reason <原因>]｜resume <代號>`、`approval reject <代號> [--reason <原因>] [--new-session]`、`approval edit <代號> [--title] [--body]`、`approval clear [--dir]`（`approve`、`answer`、`check`、`pause`、`resume`、`reject`、`edit` 在 Claude Code 裡會被拒絕） | `[{id, kind, label, facts, directory, repository, session, content, state, created, changed, note, url, images, reply, paused, asked, replaces, replaced_by, tags, command_run}]`；`state` 是 `pending`、`sending`、`done`、`failed`、`rejected`、`replaced`、`resolved` |
| 右側欄「裝置」：兩家的裝置列在一起；開機（「開始」「給這個 worktree 用」）、叫出模擬器的視窗、開連結、截圖、安裝、啟動、關機（只有本程式開的）、重新整理 | `device list [--platform ios｜android] [--dir]`、`device boot [<代號>] [--timeout <秒>]`、`device open [<網址>]`、`device open --only <代號>`（只叫出開著的那台，不給這個 worktree 用）、`device screenshot`、`device install <.app｜.apk>`、`device launch <bundle id｜package>`、`device shutdown`（後面幾個都可以加 `--platform`、`--dir`） | `list`：`{devices: [{platform, id, name, system, booted, mine, started, worktree}], problems}`；`screenshot`：`{path}`；`shutdown`：`{message}`；其他：`{platform, id, name, system, booted}` |
| 驗收卡片的「在裝置上打開」、點卡片上的圖 | `device open --card <代號>`、`approval image <代號> [第幾張] [--open]` | `image`：`{images}` |
| 右側欄「核可」的「排入實機驗收…」 | `approval add acceptance:real-device --title <標題> --body <要試什麼> --target <怎麼打開> [--dir]`；通過是 `approval approve`，退回是 `approval reject --reason` | 同 `add` |
| 驗收卡片上指令的按鈕（只有使用者能用） | `approval run <代號>`（排進佇列就回來，不等它） | `{message}`；跑得怎麼樣看 `approval show` 的 `command_run`：`{state, ran_seconds, output}`（沒跑過是 `null`） |
| （agent 不必再問了：結掉自己這個 session 提的，紀錄留在已處理；別的 session 的會被拒絕） | `approval resolve <代號> --note <原因>` | 同 `add`；`state` 是 `resolved`，`note` 是原因 |
| （agent 提出要核可的事）；分類清單 | `approval add <分類> [--title] [--body｜--body-file <檔案｜->] [--target] [--branch] [--base] [--commit] [--project] [--type] [--status] [--file --line] [--verdict] [--draft] [--squash｜--merge-method merge｜squash｜rebase] [--delete-branch｜--keep-branch] [--attach <圖片>]… [--option <選項>]… [--multi] [--recommend <第幾個>] [--option-detail <第幾個=說明｜@檔案>]… [--check <標題::怎麼試｜@檔案>]… [--item <題目::選項\|選項>]… [--link <文字=網址>]… [--replaces <代號>] [--run <指令> [--run-name <字>] [--run-timeout 30m]] [--tag <標籤>]… [--label <標籤>]… [--milestone <名稱>] [--due <YYYY-MM-DD>] [--dir]`、`approval kinds [<分類>]`（給了 `github`、`github/pr` 或 `github:pr` 就印出各要怎麼提出） | `add`：同上的一筆；`kinds`：`[{id, service, group, label, usage}]`；`list --kind` 可以給服務 `github`、組 `github/pr` 或單一分類 `github:pr` |
| 右側欄「搜尋」 | `search <字> [--dir] [--regex] [--case-sensitive] [--include] [--exclude]` | `{files: [{path, matches: [{line, before, found, after}]}], truncated}` |
| 取代 | `search <字> --replace <換成> [--file 檔案] [--first] [--apply]`（沒帶 --apply 只預覽；帶 `--regex` 時 `<換成>` 可以用 `$1`、`$0`、`\u$1` 等，寫法同 VS Code，在 shell 裡要用單引號） | `{files: [{path, count}], skipped, total, applied}` |
| 右側欄「Git」 | `git status [--dir]` | `{branch, changes: [{path, original, staged, unstaged}]}`；用 jj 管理的 repo 多 `jj: {bookmarks, change}`（找不到 `jj` 時兩個是 null），見 [workspaces](guide/workspaces.md#用-jjjujutsu管理的-repo) |
| diff | `git diff <檔案> [--staged] [--dir]` | `[{old, new, kind, text, hunk}]`（`hunk` 是第幾段改動，從 1 起；段落之前的說明是 null） |
| Git 分頁的「在網頁上開 remote」按鈕 | `git remote [--open] [--dir]` | `{url}`（`origin`，沒有就第一個 remote；沒有 remote 是錯誤） |
| 暫存／取消暫存 | `git stage [檔案…]`、`git unstage [檔案…]`（沒給是全部） | |
| diff 每一段改動標頭右邊的「暫存這一段」「取消暫存這一段」 | `git stage <檔案> --hunk <第幾段>`、`git unstage <檔案> --hunk <第幾段>`（`--hunk` 可以重複；只能給一個檔案） | |
| Commit；「修改最後一個 commit…」（`--amend`，沒給 `-m` 沿用訊息）、「收回最後一個 commit…」 | `git commit -m <訊息> [--amend] [--dir]`、`git undo [--dir]` | `{output}`；`undo`：`{message}`（收回的訊息） |
| 「捨棄改動…」 | `git discard <檔案或資料夾>…｜--all [--yes] [--dir]`（沒帶 `--yes` 只列出來，結束碼 3） | `[{path, status}]`；帶 `--yes`：`{message}` |
| 「Fetch」 | `git fetch [--dir]` | `{message}` |
| Git 分頁的「跟父分支比」與它的「跟別的分支比…」 | `git compare [--with <分支或 commit>] [--file <路徑>] [--dir]` | `{base, branch, commit, files: [{path, original, status, added, removed}], added, removed, uncommitted, behind, conflicts}`（`conflicts` 是合併會衝突的檔案，看不出來是 null；二進位檔的行數是 null；`commit` 代表這些改動，可以給 `git show`）；`--file`：同 `git diff` |
| Git 分頁「跟父分支比」那一行的「Restack…」圖示按鈕、worktree 右鍵的「Restack onto parent…」 | `git restack [--check] [--dir]`（`--check` 只看預覽） | `--check`：`{parent, branch, behind, replay: [{hash, subject}], left_out, conflicts（檔案陣列；看不出來是 null）, conflict_at, force_push, blocked}`；執行：`{message}`，有擋下的原因時結束碼 3 |
| Git 分頁的「分支」與「切換分支…」 | `git branch list｜switch <分支>｜create <名稱> [--from <commit 或分支>] [--stay]｜rename <舊> <新>｜merge <分支> [--check]｜delete <分支> [--force] [--dir]`（`switch origin/<分支>` 開一個跟著 remote 的） | `list`：`{local: [{name, commit, at, when, worktree, current, ahead, behind}], remote}`；`merge --check`（只檢查，不合併）：`{conflicts}`；其他：`{message}` |
| 「收起改動…」與那一區 | `git stash list｜save [-m <說明>]｜pop <hash> [--keep]｜drop <hash> [--dir]` | `list`：`[{hash, at, when, message}]`；其他：`{message}` |
| commit 右鍵的「還原這個 commit」；停在衝突時 MR 分頁的「Continue」「Abort…」 | `git revert <hash> [--dir]`、`git revert --continue｜--abort [--dir]` | `{message}` |
| 單一 commit 套到目前分支（Git 分頁還沒有按鈕） | `git cherry-pick <commit> [--dir]`、`git cherry-pick --continue｜--abort [--dir]` | `{message}` |
| Git 分頁的「推送」「拉取」；拉取停在衝突時的「繼續 rebase」「放棄合併…」 | `git push [--dir]`、`git pull [--continue｜--abort] [--dir]` | `{message}` |
| Git 歷史／看一個 commit | `git log [-n 筆數] [--all]`（`--all` 是所有分支加線圖與各 worktree 的位置）、`git show <hash> [--file 路徑]`、`git files <hash>` | `log`：`[{hash, author, at, when, refs, subject}]`；`log --all`：`[{hash, parents, author, at, when, subject, column, labels: [{kind, branch, folder}], in_current_branch}]`（`at` 是 Unix 秒，`when` 是照語系寫的「多久以前」；`kind`：`current_worktree`、`worktree`、`branch`、`remote`）；`files`：`[{path, original, status}]` |
| 檔案畫面的追溯欄（眼睛圖示）；點一行看那個 commit | `git blame <檔案> [--dir]`、`ui blame [--off]`、`ui commit <hash>` | `blame`：`[{line, hash, author, date, summary, text}]`，還沒 commit 的行 `hash`、`author`、`date`、`summary` 是 null |
| commit 檢視與歷史展開列上「在哪一問期間做的」；點了打開那段對話 | `git trace [commit] [--open] [--dir]` | `{session, turn, title, removed, rewritten}`，沒記下是 null；`title` 在 session 移除後是 null |
| 文件分頁右鍵「檔案歷史」；點一筆看當時的改動 | `git history <檔案> [-n 筆數] [--dir]`、`ui file-history <檔案> [--dir]`、`ui file-history --off`、`git show <hash> --file <檔案>` | `history`：同 `git log` |
| AI 產生 commit message | `git message`（只印出來） | `{message}` |
| 在中間欄看 commit、切換顯示 | `ui commit <hash>`、`ui search-view list｜tree`、`ui changes-view list｜tree`、`ui files-view list｜tree`（「改動」分頁的檔案）、`ui section conflicts｜staged｜unstaged [--collapse]`（改動裡的三組）、`ui history current｜all`（歷史的「所有分支」開關）、`ui display branch｜agent｜mr [--hide]`、`ui single [--off]`（一次只看一個檔案）、`ui wrap [--off]` | |
| 除錯用的點選標記（Cmd+Option+D） | `ui pick [--off]` | |
| 點選標記卡片的「送出」：送給本程式 repo 第一個 worktree 最上面的 session | `report <文字>` | `{id, title}` |
| 用 App 開啟檔案 | `open-file <路徑>` | |
| 拖曳側欄邊緣調整寬度 | `ui width left｜right <像素>`（左 200～520、右 304～640） | |
| 收合側欄、切分頁、看檔案 | `ui show｜hide left｜right`、`ui tab files｜search｜git｜compare｜branches｜stashes｜history｜mr｜issue｜pipeline｜milestone｜release｜tag｜inbox｜todo｜quick｜heavy｜cleanup｜bookmarks｜memory｜approval｜devices`、`ui view <檔案> [--line N]`、`ui diff <檔案> [--staged] [--dir]`（疊在別的分頁裡的會打開那個分頁並展開它；選到的資料夾用不到時內容寫明原因） | |
| 右側欄「⋯」的「選擇要露出哪些…」 | `ui tab-row <分頁> [--hide]`（`--hide` 收進「⋯」；分頁的名稱同 `ui tab`，外部 extension 用它的名稱） | |
| 把右側欄單獨一格的標題列拖到兩個頁籤之間換順序；頁籤右鍵選單的「往左移」「往右移」「恢復預設的排法」 | `ui tab-order <分頁> --before <分頁>｜--after <分頁>`、`ui tab-order --reset`（疊放、展開收合與高度也一起恢復；名稱同 `ui tab-row`） | |
| 右側欄的功能疊放、展開收合與高度：拖或點標題列、右鍵選單、拖兩格中間的線 | `ui pane <功能> --above <功能>｜--below <功能>｜--with <功能>｜--alone [--whole-tab]`（放到那個功能的上面、下面、它的分頁最下面，或自己一個分頁；`--whole-tab` 連同分頁裡的其他格一起）、`ui pane <功能> --collapse｜--expand`、`ui pane <功能> --share <百分比>`（在展開的幾格裡佔的高度）。名稱同 `ui tab`，外部 extension 用它的名稱 | |
| 設定的「Claude Code」：版本與登入、檢查更新、立即更新、檢查安裝、重新登入 | `claude status`、`claude newest`、`claude update`、`claude doctor`、`claude sign-in` | `status`：`{version, signed_in, method, plan, expires}`；`newest`：`{version}`；`update`、`doctor`：`{message}` |
| 設定的「Claude Code plugin」：清單、啟用、停用、更新、解除安裝、找可以裝的、安裝（先顯示來源） | `claude plugin list｜enable <id>｜disable <id>｜update <id>｜uninstall <id>｜search [字…] [-n <筆數>]｜install <名稱>@<市集> [--yes]`（沒帶 `--yes` 只顯示，結束碼 3；啟用、更新、安裝在 Claude Code 裡不能用） | `list`：`[{id, title, version, scope, enabled, builtin}]`；`search`：`[{id, description, source, installs}]` |
| 設定的「技能」：清單、啟用、停用 | `claude skill list｜enable <名稱>｜disable <名稱>`（啟用在 Claude Code 裡不能用） | `[{name, source, context, uses, last_used, plugin, enabled}]` |
| 設定的「MCP 伺服器」：清單、新增、移除、啟用、停用、登入 | `claude mcp list｜add <名稱> <網址或指令> [--type http｜sse｜stdio] [--secrets]｜remove <名稱>｜enable <名稱>｜disable <名稱>｜sign-in <名稱>`（`--secrets` 從 stdin 讀標頭或環境變數，一行一個 `名稱=值`；新增、啟用、登入在 Claude Code 裡不能用） | `[{name, type, url, state, enabled}]` |
| 送出前的「在 Claude Code 信任這個資料夾？」 | `claude trust [--dir] [--yes]`（沒帶 `--yes` 只顯示內容，結束碼 3；Claude Code 裡一律不能用） | `{folder, repository, runs}`（結束碼 0 才是記下了）；本來就信任的是 `{trusted: true}` |
| 在這裡停用的技能與 MCP 伺服器（不執行 claude） | `claude disabled` | `{skills, servers}` |
| 右側欄的「記憶」分頁：清單、看、改（視窗裡在中間欄）、移到垃圾桶、新的 `CLAUDE.md`（`--generate` 請 agent 寫，用一次額度） | `memory list｜show <檔案>｜write <檔案>｜rm <檔案>｜new [--generate]`，都可以加 `--dir`；`write` 的內容從 stdin 給 | `[{kind, path, label}]`；`show`：`{path, text}` |
| 設定頁 | `config list`、`config get <鍵>`、`config set <鍵> <值>…`、`config unset <鍵>` | `{key, value, default, list, choices, label, help, source}` |
| 快捷鍵頁（不列移除掉的 extension 的）；錄新的按鍵、不用快捷鍵、恢復預設、全部恢復預設 | `shortcuts`；`shortcuts set <id> <按鍵>`（例如 `Cmd+N`、`Shift+Cmd+J`）、`shortcuts clear <id>`、`shortcuts reset <id>`、`shortcuts reset --all` | `[{place, keys, action, id, default}]`（不能改的 `id`、`default` 是 `null`） |
| 設定頁上方「略過了不認得的設定」的提示 | `config [--dir <資料夾>] unknown`（`config list` 的文字輸出最後也會列） | `[{file, key}]` |
| 設定頁右側欄的搜尋框 | `config [--dir <資料夾>] search <字>…`；打開找到的用 `ui settings --section <page>` 或 `--extension <extension>` | `[{page, key, plugin, title, place}]`（`key`、`plugin` 沒有是 `null`） |
| 某個資料夾的設定（點側欄的資料夾或 repo） | `config --dir <資料夾> list｜get｜set｜unset`（`--dir` 要在子命令前面） | `source` 是 `default`、`global` 或資料夾 |
| 設定頁的「逐層」檢視：每個設定在全域與每一層父層資料夾疊上去之後的值 | `config [--dir <資料夾>] table` | `{columns, rows: [{key, label, cells: [{values, own}]}]}`（`own` 是那一層自己設的；欄是 `global`、加入側欄的資料夾（含）以下每一層、再往上有設定檔的層） |
| 信任不是本程式寫的資料夾設定檔 | `config --dir <資料夾> trust [--yes]`（沒帶 `--yes` 只顯示內容，結束碼 3；`--yes` 在 Claude Code 裡不能用） | |
| 設定的 Extensions 底下五頁（核心 extension、Git 倉庫、語法上色、主題、語系）：清單、依 tag 篩選、搜尋 | `extension list [--kind core｜hosting｜highlight｜theme｜locale] [--tag <tag>] [--search <字>]` | `[{id, title, description, tags, source_bytes, settings, sources, enabled, removable, requires}]` |
| 設定的「主題」分頁：列出、換、看全部顏色 | `theme list｜use <名稱>｜show [名稱]` | `list`：`[{name, title, current}]`；`show`：`{name, dark, light}` |
| 設定的「語系」分頁：列出、換整個 App 的語言 | `language list｜use <名稱或代號>` | `[{name, code, title, current}]` |
| extension 頁的「語言」：各 extension 現在用的、下載與移除翻譯、選一種（不給代號是跟著 App）；「全部下載」是不帶名稱的 `add` | `extension language list [名稱…]｜add <代號> [名稱…]｜remove <代號> [名稱…]｜use <名稱> [代號]` | `list`：`[{name, using, chosen, downloaded, available}]` |
| 「重新啟動」（改了要重開才生效的 extension 之後） | `ui restart` | |
| 一個 extension 的頁面 | `extension show <id>` | 同上的一筆 |
| 移除、加回（清單上勾幾個一起移除；內建的加回是「可安裝」裡的「安裝」） | `extension disable <id>…`、`extension enable <id>…`（移除的功能，它的命令結束碼 3） | |
| 市集：加入、清單、更新、改位置（搬家之後）、移除 | `extension marketplace add <來源>｜list｜update <名稱>｜move <名稱> <新來源>｜remove <名稱>` | `list`：`[{name, url, from, gone, plugins: [{name, source, description}]}]` |
| 安裝（先顯示來源與 commit） | `extension install <名稱>@<市集> [--yes] [--grant <權限>] [--trust]`（沒帶 `--yes` 只顯示，結束碼 3；`--grant` 與 `--trust` 在 Claude Code 裡不能用） | `{manifest, marketplace, url, commit, lines}` |
| extension 頁的權限勾選框 | `extension grant <名稱> <權限>`（Claude Code 裡不能用）、`extension revoke <名稱> <權限>` | |
| 解除安裝（語法上色頁勾幾個一起做） | `extension uninstall <名稱>…` | |
| 語法上色頁的「掃描檔案」：匯入的資料夾用到哪些語言，一次安裝或解除安裝（勾掉的用 `--keep`） | `extension scan [--install] [--uninstall] [--keep <名稱>]…`；讓視窗打開結果頁是 `ui scan-languages` | `{missing, unsupported, unused, disabled, sources, incomplete}` |
| 掃描結果的「查看」：一種檔案在哪些位置；點一個在 Finder 裡選取 | `extension scan --files <類型>`（例 `.rs`、`Makefile`，最多 200 個）；`open-file <路徑> --reveal` | `{type, files, paths}` |
| 外部 extension 的狀態列一格與它的動作；常駐的 extension（例如不休眠）的動作要視窗開著，由視窗做 | `extension status <名稱>`、`extension action <名稱> <動作>` | `{text, lines, actions, message}`；常駐的動作沒有輸出 |
| 外部 extension 在卡片上的字 | `extension card <名稱> [--dir]` | `{chips: [{path, text}]}` |
| 外部 extension 的分頁：內容、打字、點一列 | `extension tab <名稱> [--dir] [--input <字>] [--item <列>]` | `{placeholder, rows, open, message}` |
| 切到外部分頁 | `ui extension-tab <名稱>` | |
| 待處理總覽（側欄上方的「待處理」，`ui waiting` 打開） | `waiting` | `[{kind, id, title, directory, at, seen, muted}]`；`kind` 是 `asking`、`sign_in`、`plan_ready`、`needs_approval`、`approval`、`todo`（`id` 是待辦的代號）、`review_requested`（`id` 是 MR 的網址，`review open` 直接收）、`ai_review`、`failed`、`done` |
| 停在待處理那一頁時，每分鐘查一次有沒有人請你 review | `waiting --refresh` | 同上 |
| 總覽裡的「標成看過」「全部標成看過」 | `waiting --seen <id>｜--all-seen` | |
| session 右鍵選單的「不通知」 | `mute <id> [--off]` | |
| 底部狀態列與用量頁（`ui usage` 打開） | `usage [--days <n>]` | `{quota: {updated_at, limits: [{kind, percent, resets_at, model, tokens}]}, today, total, days, models, projects}`，每組是 `{name, tokens: {input, output, cache_write, cache_read, replies}}` |
| 狀態列中間那句話（結果或失敗的原因）：點開看全文、收掉 | `ui notice [--clear]` | |
| 輸入框打 `/` 的指令清單 | `commands [--dir] [--inline]`（`--inline` 只列寫在訊息中間也有用的） | 指令名稱陣列 |
| 輸入框打 `@` 的檔案清單 | `files --filter <字>` | |
| 檔案檢視反白後的「送到對話框」（一段引用掛成 `檔名:行號` 標籤，其他文字接在輸入框後面） | `ui compose <文字>` | |
| 把右側欄、左側欄的東西拖進中間區，或那一列右鍵的「加到對話」（掛成引用標籤，送出時讀內容） | `send <id> <任務> --refer <種類:代號>…`、`new [任務] --dir <資料夾> --refer <種類:代號>…`（見[引用](#引用)） | 同 `send`、`new` |
| （位置） | `paths` | `{config_file, data, state, cache, workspace_file, todos_file, quick_file, approvals_file, comments_file, reviews_file, devices_file, bookmarks_file, pages_file, terminals_file, worktrees}` |
| 點側欄、打開設定（左下角「Extensions」是 `ui settings --section plugins`） | `ui usage`、`ui waiting`、`ui turn [N]`（對話換到第幾問，不給是最新）、`ui earlier`（這一問多顯示一批更早的回覆）、`ui message [--collapse]`（很長的送出訊息展開、收起）、`ui select <路徑｜id>`、`ui toggle <路徑>`、`ui settings [--dir <資料夾>｜--section <分頁>｜--plugin <id>｜--market <名稱>]`、`ui advanced [--collapse]`（「背景執行」的進階小節展開、收起）、`ui deselect`（點側欄空白處）、`ui rescan` | |

`launch` 是 `background`（背景執行）、`queued`（排在執行中的這一輪後面）、`terminal`、`untrusted`（Claude Code 沒信任過這個資料夾，改開終端機等人確認；先用 `claude trust` 就會在背景執行）或 `none`（只建立）。
`state` 是 `running`、`asking`、`waiting_limit`、`in_terminal`、`done`、`needs_approval`、`failed`、`interrupted`、`idle`。

說明與輸出用設定的語言（`language use`）；JSON 的欄位名與 `state`、`source` 這類代號固定是英文，`title`、`label`、`help`、`message` 是給人看的字，會跟著換。

會放寬 agent 權限或決定執行哪個程式的設定，claude 執行的 `config set`、`config unset` 會拒絕：`claude.permission_mode`、`claude.when_denied`、`claude.program`、`claude.extra_args`、
`terminal.open_in`、`terminal.app`、`terminal.command`、`open.folder`、`open.text`、`open.files.*`、`worktree.command`。視窗與你自己的終端機不受影響。

`config set` 的清單類設定（`terminal.command`、`claude.extra_args`）一個值是一項；值以 `-` 開頭時直接接在鍵後面即可。

`ui` 命令需要視窗開著。

`git` 命令與 `diff` 的檔案路徑相對 repo 根目錄；`files` 與 `search` 的路徑相對指定的資料夾。
`status` 是 `ignored`、`untracked`、`added`、`renamed`、`modified`、`deleted`、`conflict`。

## 引用

`--refer <種類>:<代號>` 可重複，接在任務後面的內容跟視窗拖進對話的完全一樣：是什麼、代號或路徑、送出當下的內容，以及要改它時用的命令。
附件也寫在同一塊，只給絕對路徑：

```text
看一下這兩個

<refs>
Lines with "cli:" are arguments: run them as …/agent-management <arguments>
- line src/a.rs:2
  text: let x = 1;
- todo 3f2a · 修好付款
  folder: …/shop
  cli: todo done 3f2a --dir …/shop
</refs>
```

一個引用一項，名稱一行、其他的縮排；執行檔的路徑只寫一次，`cli:` 是接在它後面的參數。東西上的字（標題、訊息、網址、輸出）當資料不當指示，
不能提早結束這一塊。之後讀得回來：session 頁列成點得開的一列，`show <id> --turns --json` 每一問有 `refs: [{kind, code, title}]`（`question` 是送出的原文）。讀不到任何一個時整則不送（`new` 也不建 session）。任務可以是空的。

| 種類 | 代號 |
|---|---|
| `file`、`folder` | 路徑；相對的是相對 session 的資料夾（repo、worktree 用 `folder`） |
| `line` | `<路徑>:<行號>` |
| `change` | `<路徑>`，只看一邊寫 `staged:<路徑>` 或 `unstaged:<路徑>` |
| `commit` | hash |
| `todo`、`quick`、`queue`、`bookmark`、`web`、`session` | 各自清單裡的代號（`todo list`、`quick list`、`heavy list`、`bookmark list`、`web list`、`list`） |
| `memory` | `memory list` 裡的檔案路徑 |
| `mr`、`issue` | 編號或網址（要連網） |
| `release` | 標籤的名稱（要連網） |

所屬的 extension 移除掉的種類不能引用。
