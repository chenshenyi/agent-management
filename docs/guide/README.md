# 使用說明

一頁講一件事。畫面上看到什麼，從這張表找，名稱照繁體中文的介面寫（App 內建英文，[換語言](extensions.md#語系)）；命令列的完整對照在 [cli.md](../cli.md)。

| 畫面區域 | 有什麼 | 看哪一頁 |
|---|---|---|
| 螢幕頂端的選單列 | App、File、Edit、View、Session、Window、Help | [下面](#選單列) |
| 標題列 | 收合左右側欄；左邊寫現在看的是什麼（session 的標題、資料夾與分支、網頁、終端機）；右邊是依它出現的動作：新增網頁、session、[終端機](open/terminal.md)（單純的 shell，不是 session）、worktree；看 session 時沒有新增網頁，是停止（執行中才有）與「⋯」：在終端機查看、重新命名、不通知、分支、存成 Markdown 與移除。窄時按鈕只留圖示 | [workspaces](workspaces.md)、[sessions](sessions.md) |
| 左側欄 | Workspaces：匯入的資料夾、repo、worktree、session，以及開著的網頁與終端機；搜尋框旁邊是篩選與跳轉、搜尋的放大鏡；左下角是「設定」、「Extensions」與「快捷鍵」 | [workspaces](workspaces.md)、[用 jj 的 repo](workspaces.md#用-jjjujutsu管理的-repo) |
| 左側欄上方的「待處理」 | 所有資料夾裡等你處理的事，與系統通知 | [attention](attention.md) |
| 中間區 | 資料夾、repo、worktree 頁（在跑的、worktree、等你處理的、歷史 session）；session 頁的一問一答、背景任務、context 用量、目標、旁問與輸入框 | [sessions](sessions.md) |
| 中間區的檔案畫面 | 檔案內容與編輯、圖片、diff、commit、逐行意見與 AI review | [review](review.md) |
| 右側欄 | 文件、搜尋；在 git repo 裡還有 Git、標籤、改動，remote 在 GitHub 或 GitLab 時有 MR、issue、pipeline、里程碑（改動要選到 session，或打開了 MR） | [review](review.md) |
| 右側欄 | 待辦、快速指令、佇列（吃資源的指令排隊） | [tasks](tasks.md) |
| 右側欄的「記憶」 | agent 會讀到的 `CLAUDE.md`、rules 與 Claude Code 記住的 | [claude-code](claude-code.md#claudemd-與記憶) |
| 右側欄的「清理」 | 開發工具留下的產物與快取佔多少，選了移到垃圾桶 | [workspaces](workspaces.md#清理開發產物) |
| 右側欄 | 核可、驗收、排入實機驗收 | [approvals](approvals.md) |
| （agent 執行的命令） | session 之間派工、回報、等待 | [together](together.md) |
| 右側欄的「裝置」（iOS、Android 專案） | 每個 worktree 的模擬器：開機、安裝、截圖、叫出視窗 | [workspaces](workspaces.md#模擬器) |
| 標題列的「新增網頁」、右側欄「書籤」 | 開一個網頁（列在左側欄）、每個資料夾的書籤、匯入 Safari 的 cookie | [web](open/web.md) |
| 標題列的「新增終端機」、左側欄的終端機列 | 在 App 裡跑指令 | [terminal](open/terminal.md) |
| 底部狀態列 | 左邊是額度，右邊是市集 extension 的（不休眠、CPU） | [usage](usage.md) |
| 設定 | 全域與各資料夾的設定、信任、版本與檔案位置 | [settings](settings.md) |
| 設定的 Claude Code | 版本與登入、Claude Code 的 plugin 與技能、MCP 伺服器 | [claude-code](claude-code.md) |
| 設定的 Extensions | 核心 extension、Git 倉庫、語法上色、主題、語系（換語言）、市集 | [extensions](extensions.md) |

右側欄對應的是選到的資料夾、repo、worktree，或 session 的工作目錄；拖左邊緣調整寬度，下次開啟照舊。
只列選到的資料夾用得到的分頁：不是 git repo 就沒有 Git、標籤、改動，remote 不在 GitHub、GitLab 就沒有 MR、issue、pipeline、里程碑；不是 iOS、Android 專案或沒有模擬器工具就沒有裝置。原本開著的分頁在這裡沒有時先顯示別的，回到有的資料夾會自己換回來。
分頁列只露出常用的：文件、搜尋、Git、MR、待辦、核可、裝置，還有自己裝的。其他（issue、pipeline、里程碑、標籤、快速指令、佇列、清理、書籤、記憶、改動）收在右邊的「⋯」，點了就打開；正在看的會暫時接在分頁列最後，切走就收回去。
要換成自己常用的，按「⋯」→「選擇要露出哪些…」勾選，下次開啟照舊；清單只有選到的地方用得到的分頁。收起來的核可有事等你時，「⋯」上有紅點。
順序用拖的改：左右拖一個分頁，藍線是放開會落下的地方；不方便拖就按右鍵選「往左移」「往右移」，「恢復預設順序」也在那裡。下次開啟照舊，這個資料夾用不到的分頁、移除又裝回來的 extension 都會留著自己的位置。
收在「⋯」裡的要先露出來才能拖；命令列 `ui tab-order` 兩種都能移。
放不下時，沒選到的只留圖示，滑過顯示名稱。

說明文字、session 頁、設定頁的文字整段都可以選取、拷貝；檔案畫面一次選一行，排版過的回覆一次只能在一段裡選取。
側欄與檔案樹的列是點選用的，不能選字。

Cmd+K、Cmd+P、Shift+Cmd+F（或側欄搜尋框旁的放大鏡）直接找 session、檔案與說過的話，見[快速跳轉](workspaces.md#快速跳轉)。

## 選單列

跟畫面上的按鈕做同樣的事，也列出各自的快捷鍵（完整清單在左下角的「快捷鍵」）。

| 選單 | 有什麼 |
|---|---|
| Agent Management | 關於、設定（Cmd+,）、Extensions、服務、隱藏、結束（Cmd+Q） |
| File | 新的 session、終端機、網頁、worktree；加入資料夾、用設定的 App 開資料夾、關閉（Cmd+W） |
| Edit | 還原、重做、剪下、拷貝、貼上、全選、在這個檔案裡找 |
| View | 收合或展開左右側欄、右側欄的每一個分頁、待處理、用量、快速跳轉 |
| Session | 在終端機查看、停止、重新命名、不通知、分支對話、存成 Markdown |
| Window、Help | 視窗的最小化與縮放；說明文件、快捷鍵、回報問題 |

- 項目固定，現在不能用的變灰（右鍵選單則是直接不列）；移除掉的 extension 的項目不列。
- 有對話框開著時，只有編輯、結束與說明這幾項能按。
- Cmd+W 先收掉中間開著的設定、檔案、用量、待處理頁，或網頁與終端機（終端機還有程式在跑會先問）；中間沒有這些時關視窗，App 跟著結束。
