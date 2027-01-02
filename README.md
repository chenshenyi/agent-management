<h1 align="center">
  <img src="packaging/icon.svg" alt="" width="64" valign="middle" /> Agent Management
</h1>

<h3 align="center">同時跑好幾個 Claude Code，只在需要你時停下來。</h3>

<p align="center">
  把 repo、worktree 與 agent 放在同一個 Mac 視窗。agent 在背景執行，你看的是每一問與它的回覆；<br />
  想親自接手時，在終端機打開同一段對話。
</p>

<p align="center">
  <sub>macOS · 只支援 Claude Code · 用你自己的訂閱，不需要 API key · MIT</sub>
</p>

<p align="center">
  <a href="#安裝"><b>安裝</b></a> &nbsp;·&nbsp; <a href="docs/guide/README.md"><b>使用說明</b></a> &nbsp;·&nbsp; <a href="docs/cli.md"><b>命令列</b></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero/dark.png" />
    <img src="docs/images/hero/light.png" alt="主視窗：左邊是 repo、worktree 與 session，中間是一問一答，右邊的 Git 分頁疊著改動、比較、分支、收起的改動與歷史，各自展開收合" width="960" />
  </picture>
</p>

## 功能

<table>
<tr>
<td width="50%" valign="middle">

### 平行的 worktree

一個任務一個 worktree，好幾個 agent 同時做也不會互相改到檔案。側欄標出誰在跑、誰做完了、誰在等你；拖曳就能換位置。

[說明 →](docs/guide/workspaces.md)

</td>
<td width="50%">
  <a href="docs/guide/workspaces.md"><img src="docs/images/worktrees.png" alt="側欄裡兩個 repo 的 worktree 與 session，各自標著狀態、MR 與待核可數" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### 一問一答，不看雜訊

只顯示你送出的訊息與 agent 的回覆，不列工具呼叫與思考。表格與程式碼都排版好，檔案路徑點了就打開。

[說明 →](docs/guide/sessions.md)

</td>
<td width="50%">
  <a href="docs/guide/sessions.md"><img src="docs/images/conversation.png" alt="一則訊息與排版過的回覆，有表格、上色的程式碼與檔案連結" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### 想到就先排隊

agent 還在跑也能繼續交代，訊息會依序送出。還沒送的可以改、換順序、合併或拿掉。

[說明 →](docs/guide/sessions.md#排隊)

</td>
<td width="50%">
  <a href="docs/guide/sessions.md#排隊"><img src="docs/images/queue.png" alt="兩則排隊中的訊息，各有編輯與移除按鈕" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### 需要同意時才問你

agent 要執行沒放行的指令時會停下來，列出完整內容，等你允許或拒絕；常問的可以設成這個資料夾以後都允許。想先看它打算怎麼做，就選「只規劃」。

[說明 →](docs/guide/sessions.md#需要你同意的動作)

</td>
<td width="50%">
  <a href="docs/guide/sessions.md#需要你同意的動作"><img src="docs/images/permission.png" alt="claude 要執行 npm install，下面是拒絕、這個資料夾以後都允許與允許這一次三個按鈕" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### 送出去之前先核可

開 PR、留 review、推送、開 Jira 單：agent 先提出來，一件一張卡片，你看過、改過才送。
agent 的提問與驗收也在卡片上直接回答，結果送回那段對話。

[說明 →](docs/guide/approvals.md)

</td>
<td width="50%">
  <a href="docs/guide/approvals.md"><img src="docs/images/approvals.png" alt="核可分頁照 session 分層：一張附選項說明的提問、一張分項的網頁驗收，都能直接在卡片上回答" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### 看改動、直接 commit

檔案樹、全文搜尋與取代、上色的 diff、暫存與歷史都在旁邊。也能只看某一則訊息之後改了什麼，或讓 AI 寫 commit message。

[說明 →](docs/guide/review.md)

</td>
<td width="50%">
  <a href="docs/guide/review.md"><img src="docs/images/review.png" alt="左邊是 Rust 檔案的 diff，右邊是已暫存的檔案、改動與 commit 歷史" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### GitHub 與 GitLab

目前分支的 MR、檢查過了沒、有沒有人核准、合併後會關掉哪個 issue；issue、pipeline、里程碑、release 與標籤各有自己的分頁，用不到的可以移除。用你已經登入的 `gh`、`glab` 查。

點一個 MR、issue 或 release，就在中間欄打開整頁：說明、對話、reviewer、標籤與檢查都在一起，直接回覆、標成解決、改說明，不必開網頁。

這個 repo 要處理的 MR（等你 review、未讀、要修改的）集中列在一起；全部 repo 的通知與待辦在[通知匣](docs/guide/attention.md#通知匣)一次看完。MR 可以直接在 App 裡 [review](docs/guide/review.md#review-一個-mr)：不切換分支就看 diff、逐行留意見，整份一次送出；自己寫過的留言也能改。

看完就在這裡核准、要求修改、合併（選 merge commit、squash 或 rebase，要不要刪掉分支），合併過的可以 cherry-pick 或還原到目前分支；pipeline 看得到 log，也能重跑。

[說明 →](docs/guide/review.md#github-與-gitlab)

</td>
<td width="50%">
  <a href="docs/guide/review.md#github-與-gitlab"><img src="docs/images/github.png" alt="左邊是一個 MR 的整頁：合併、看改動、說明與對話；右邊是 MR 分頁：切換狀態與搜尋、reviewer、指派、標籤、里程碑、失敗的檢查與要處理的留言" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### 快速指令與排程

把常用的指令存起來，在終端機、背景或交給 agent 執行，也可以照 cron 排程定時跑。資料夾裡的 repo 與 worktree 都用得到上層的指令。

[說明 →](docs/guide/tasks.md#快速指令)

</td>
<td width="50%">
  <a href="docs/guide/tasks.md#快速指令"><img src="docs/images/quick-commands.png" alt="四個快速指令：背景跑完成功的測試、終端機的伺服器、排定時間的 agent、來自上層資料夾的 git fetch" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### 看得到額度

5 小時與每週額度還剩多少、何時重置、用得比時間快還是慢；再往下是每天、各模型、各專案的用量。

[說明 →](docs/guide/usage.md)

</td>
<td width="50%">
  <a href="docs/guide/usage.md"><img src="docs/images/usage.png" alt="用量頁：目前 session 剩 66%，本週剩 48%，條上標著時間已過的比例，下面是最近 14 天" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### Claude Code 也在這裡管

版本與登入、它的 plugin 與技能佔多少 context、MCP 伺服器連上沒，以及 agent 會讀到的 `CLAUDE.md` 與記憶，不用進終端機就能看、能改。

[說明 →](docs/guide/claude-code.md)

</td>
<td width="50%">
  <a href="docs/guide/claude-code.md"><img src="docs/images/claude-code.png" alt="設定的技能頁：每個技能從哪裡來、每一輪佔多少 token、用過幾次，右邊是停用按鈕" width="100%" /></a>
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### 主題、語系與 extension

十幾種主題、59 種語言的語法上色；介面內建英文，繁體與簡體中文裝了就能換。內建功能不用的可以移除，也能從別人的市集安裝。

[說明 →](docs/guide/extensions.md)

</td>
<td width="50%">
  <a href="docs/guide/extensions.md"><img src="docs/images/themes.png" alt="主題頁，深色的 Tokyo Night 使用中，每個主題列出深色與淺色的色票" width="100%" /></a>
</td>
</tr>
</table>

**還有這些：**

- **[每件事都有命令](docs/cli.md)**：視窗做得到的，命令列也做得到，agent 可以自己操作。
- **[吃資源的指令排隊](docs/guide/tasks.md#佇列)**：agent 的建置與整套測試排成一條隊伍，一次只跑一個，電腦不會被壓垮；不必安裝別的程式。
- **[清理開發產物](docs/guide/workspaces.md#清理開發產物)**：找出各個 repo 與 worktree 的 `target`、`node_modules`，與用戶資料夾裡的工具快取，看佔多少，選了移到垃圾桶。
- **[終端機](docs/guide/open/terminal.md)**：在 App 裡開 shell，跟 session 一起列在左側欄，切走時裡面的程式照跑。
- **[網頁與書籤](docs/guide/open/web.md)**：在 App 裡看 `localhost` 或 PR；書籤放在資料夾，底下的 repo 都看得到；可以匯入 Safari 的登入狀態。
- **[快速跳轉](docs/guide/workspaces.md#快速跳轉)**：Cmd+K 找 repo、worktree、session，Cmd+P 找檔案，Shift+Cmd+F 搜尋所有對話裡說過的話。
- **[CSV 與資料庫](docs/guide/review.md#csv-與資料庫)**：CSV 檔與 SQLite 資料庫直接當表格看、排序、尋找，點一格就能改。
- **[編輯文字檔](docs/guide/review.md#編輯文字檔)**：在檔案畫面直接改；agent 同時改過就不蓋掉。
- **[逐行留意見](docs/guide/review.md#逐行留意見)**：看 diff 時點行號寫意見，看完一次交給 agent，或當成 PR 的 review 留言。
- **[讓 AI review](docs/guide/review.md#讓-ai-review)**：請 claude 在改動或 MR 裡找錯誤、安全問題或可以整理的地方，你挑要的再送出去。
- **[待處理與通知](docs/guide/attention.md)**：等你回答的、失敗的、做完還沒看的、要核可的、GitHub 與 GitLab 上請你 review 的集中一處；你在用別的 App 時跳 macOS 通知。
- **[驗收](docs/guide/approvals.md#驗收)**：agent 附截圖請你試，也能把要在實機上試的排進同一份清單；你標通過，或寫原因退回，agent 接著做。
- **[模擬器](docs/guide/workspaces.md#模擬器)**：iOS、Android 專案每個 worktree 一台，agent 在上面安裝、截圖（還沒有在真的 Xcode 與 Android SDK 上測過）。
- **[待辦](docs/guide/tasks.md#待辦)**：每個資料夾一份，選上層時列成一棵樹；agent 會把之後要處理的事自己記進來。
- **[引用到對話](docs/guide/sessions.md#送出訊息)**：在檔案或 diff 裡反白，帶著 `檔名:行號` 送給 agent。
- **[搜尋與取代](docs/guide/review.md#搜尋與取代)**：支援 regex 與 VS Code 的 `$1` 寫法，改之前先預覽。
- **[背景任務](docs/guide/sessions.md#背景任務)**：agent 丟到背景的指令與 subagent 在做什麼、跑多久，點開看輸出或回覆。
- **[Context 用量與壓縮](docs/guide/sessions.md#context-用量與壓縮)**：看得到還剩多少空間，需要時一鍵壓縮。
- **[做到達成為止](docs/guide/sessions.md#做到達成為止)**：給一個完成條件，agent 沒達成就繼續做，隨時可以放棄。
- **[旁問](docs/guide/sessions.md#旁問)**與**[分支](docs/guide/sessions.md#從這裡分出另一條)**：問一句不打斷它，或從這裡分出另一段對話試別的做法。
- **[接續舊對話](docs/guide/sessions.md#資料夾頁與歷史-session)**：在別處用 Claude Code 做過的也列得出來。
- **[額度恢復後接著做](docs/guide/sessions.md#額度用完時)**：打開後，用完額度的 agent 會等到重置再繼續（預設關）。
- **[每個資料夾自己的設定](docs/guide/settings.md#每個資料夾自己的設定)**：模型、權限、終端機都能逐層覆蓋。
- **[不休眠](docs/guide/usage.md#狀態列右邊)**：讓 Mac 醒著，等 agent 做完（從市集裝的 extension）。

## 安裝

目前要從原始碼建置。需要 macOS、[mise](https://mise.jdx.dev/) 與已登入的 [Claude Code](https://claude.com/claude-code)。在 clone 下來的資料夾裡執行：

```sh
mise trust && mise install
mise run package        # 打包成 Agent Management.app，裝到 ~/Applications
```

GitHub、GitLab、Jira 的功能是選用的，要另外裝好並登入 `gh`、`glab`、`acli`。

## 開始使用

1. 打開 Agent Management。介面一開始是英文，要換成中文，到左下角 Extensions → Languages 安裝 `locale-zh-hant`，再按「繁體中文」的 Apply。
   接著按左側欄的 `＋` 加入放專案的資料夾，裡面的 repo 會自動列出來。
2. 選一個 repo，按上方的「worktree」開一個新分支。
3. 按「session」，寫下要做的事。
4. 去做別的事。側欄顯示「等你確認」或「完成」時再回來看。

不想開視窗也可以，同一支程式帶子命令就是命令列版：

```sh
mise run app -- new --dir <資料夾> "任務內容"
mise run app -- list
mise run app -- show <id>
mise run app -- tree --json
mise run app -- config set claude.permission_mode auto
mise run app -- ui select <路徑>      # 操作開著的視窗
```

## 使用前要知道

- **會用你的額度。** 送出訊息跟直接用 `claude -p` 一樣算；有人回報背景執行的 5 小時額度扣得比互動模式快。[量過的數字 →](docs/guide/usage.md#本程式多用了多少)
- **核可不是安全邊界。** 它防止 agent 順手送出去；放行了 `git push`、`gh` 的 agent 還是能自己做。GitLab 只有一部分、Jira 則完全沒有對真的服務測過送出。[詳細 →](docs/guide/approvals.md#限制)
- **外部 extension 可能執行程式。** 安裝前會顯示級別與權限，只加信得過的市集。[詳細 →](docs/guide/extensions.md#安全)
- **改檔案只收 256 KB 以內的 UTF-8 文字檔。**
- **排程預設只在視窗開著時跑**；要關著也跑，得[一個一個核可](docs/guide/tasks.md#排程)。系統通知只在視窗開著時有（關著時 agent 照樣做完，下次打開列在「待處理」）。

其他限制寫在各頁說明裡。

## 文件

| 想知道 | 看 |
|---|---|
| 每個功能怎麼用 | [使用說明](docs/guide/README.md) |
| 視窗操作對應的命令 | [命令列](docs/cli.md) |
| 寫一個 extension、主題或語言 | [`create-extension` skill](https://github.com/chenshenyi/agent-management-plugins/blob/main/.claude/skills/create-extension/SKILL.md)（給 Claude Code 或自己照著做）、[extension 結構](docs/extensions.md) |
| 改這個程式 | [開發](docs/development.md)、[檔案格式](docs/formats.md)、[診斷與缺口](docs/roadmap.md) |
| 回報安全性問題 | [SECURITY.md](.github/SECURITY.md) |

## 授權

MIT（見 [LICENSE](LICENSE)）。

視窗介面用 [Slint](https://slint.dev/) 建置，依 Slint 的 Royalty-free License 使用；
MIT 授權只涵蓋這個 repo 的程式碼。條款見 [slint.dev/terms-and-conditions](https://slint.dev/terms-and-conditions)。
