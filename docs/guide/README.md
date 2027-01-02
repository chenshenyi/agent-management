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
| 右側欄 | 文件、搜尋、Git、標籤、改動，以及 GitHub、GitLab 的 MR、issue、pipeline、里程碑、release；每個功能都能[疊放與移動](#右側欄怎麼排) | [review](review.md) |
| 右側欄的「通知匣」 | 全部 repo 在 GitHub 的未讀通知與 GitLab 的待辦 | [attention](attention.md#通知匣) |
| 右側欄 | 待辦、快速指令、佇列（吃資源的指令排隊） | [tasks](tasks.md) |
| 右側欄的「記憶」 | agent 會讀到的 `CLAUDE.md`、rules 與 Claude Code 記住的 | [claude-code](claude-code.md#claudemd-與記憶) |
| 右側欄的「清理」 | 開發工具留下的產物與快取佔多少，選了移到垃圾桶 | [workspaces](workspaces.md#清理開發產物) |
| 右側欄 | 核可、驗收、排入實機驗收 | [approvals](approvals.md) |
| （agent 執行的命令） | session 之間派工、回報、等待 | [together](together.md) |
| 右側欄的「裝置」 | 每個 worktree 的模擬器：開機、安裝、截圖、叫出視窗 | [workspaces](workspaces.md#模擬器) |
| 標題列的「新增網頁」、右側欄「書籤」 | 開一個網頁（列在左側欄）、每個資料夾的書籤、匯入 Safari 的 cookie | [web](open/web.md) |
| 標題列的「新增終端機」、左側欄的終端機列 | 在 App 裡跑指令 | [terminal](open/terminal.md) |
| 底部狀態列 | 左邊是額度，中間是剛才那件事的結果或失敗的原因，右邊是市集 extension 的（不休眠、CPU） | [usage](usage.md) |
| 設定 | 全域與各資料夾的設定、信任、版本與檔案位置 | [settings](settings.md) |
| 設定的 Claude Code | 版本與登入、Claude Code 的 plugin 與技能、MCP 伺服器 | [claude-code](claude-code.md) |
| 設定的 Extensions | 核心 extension、Git 倉庫、語法上色、主題、語系（換語言）、市集 | [extensions](extensions.md) |

## 右側欄怎麼排

右側欄對應的是選到的資料夾、repo、worktree，或 session 的工作目錄；拖左邊緣調整寬度，下次開啟照舊。
每個功能都是獨立的一格，一格一個分頁或好幾格疊在同一個分頁都可以；分頁的圖示與名稱是最上面那一格的。一開始只有 Git 疊著五格：改動、比較（跟父分支比）、分支、收起的改動、歷史，其他各自一個分頁。

每一格最上面都有一條標題列，單獨一格的分頁也有：點了展開或收合，按住就能拖。上面的頁籤只用來切換，自己不能拖。

- **疊進別的分頁**：把標題列拖到另一個頁籤的中間放開，接在那個分頁的最下面。
- **自己一個分頁**：把標題列拖到兩個頁籤之間放開。單獨一格的分頁也這樣換左右順序。
- **換上下順序**：把標題列拖到同一個分頁的另一格上，藍線是放開會落下的地方；按 Esc 取消。
- **展開收合**：點標題列。收合的只佔標題的高度，空間給其他格；兩格中間的線可以拖，拖到別格縮到底了還能繼續，拖回來時它們也跟著回到原本的高度。
- **一開始就收著的**：比較、分支、收起的改動，以及跟別的疊在一起時的 MR、issue、pipeline、里程碑、release、標籤與通知匣（收著就不連網）。自己一個分頁的一律展開；展開或收合過就照你的。
- **整疊一起搬**：在頁籤上按右鍵，往左移、往右移或合併到別的分頁。
- 不方便拖就在頁籤或標題列上按右鍵，同樣的事都在選單裡，改過之後多一項「恢復預設的排法」。

排法、展開收合與高度下次開啟照舊；移除又裝回來的 extension 也留著自己的位置。
分頁不會因為選到不同的資料夾而出現或消失：這裡用不到的（不是 git repo 的 Git、remote 不在 GitHub 或 GitLab 的 MR、不是 iOS 或 Android 專案的裝置）留在原位，內容寫著為什麼沒有東西。移除或停用的 extension 才不列。

分頁列只露出常用的：文件、搜尋、Git、MR、待辦、核可，還有自己裝的。其他（issue、pipeline、里程碑、release、標籤、通知匣、快速指令、佇列、清理、書籤、記憶、改動、裝置）收在右邊的「⋯」，點了就打開；正在看的會暫時接在分頁列最後，切走就收回去。
要換成自己常用的，按「⋯」→「選擇要露出哪些…」：勾選要露出的，上下拖曳改順序（收起來的也能拖，就是「⋯」裡的順序），下次開啟照舊。收起來的核可有事等你時，「⋯」上有紅點。
命令列 `ui tab-order`、`ui pane` 兩種都能移。
放不下時，沒選到的只留圖示，滑過顯示名稱。

## 選字與尋找

說明文字、session 頁、設定頁的文字整段都可以選取、拷貝；檔案畫面一次選一行，排版過的回覆一次只能在一段裡選取。
側欄與檔案樹的列是點選用的，不能選字。

Cmd+K、Cmd+P、Shift+Cmd+F（或側欄搜尋框旁的放大鏡）直接找 session、檔案與說過的話，見[快速跳轉](workspaces.md#快速跳轉)。

## 選單列

跟畫面上的按鈕做同樣的事，也列出各自的快捷鍵（完整清單在左下角的「快捷鍵」）。

按住 Cmd 時照鍵盤配置自己的規則：用「Dvorak - QWERTY ⌘」時 Cmd+C、Cmd+V 就是 QWERTY 的 C、V 位置，用注音等輸入法時照英文字母。

| 選單 | 有什麼 |
|---|---|
| Agent Management | 關於、設定（Cmd+,）、Extensions、服務、隱藏、結束（Cmd+Q） |
| File | 新的 session、終端機、網頁、worktree；加入資料夾、用設定的 App 開資料夾、關閉（Cmd+W） |
| Edit | 還原、重做、剪下、拷貝、貼上、全選、在這個檔案裡找 |
| View | 收合或展開左右側欄、右側欄的每一個分頁、待處理、用量、快速跳轉 |
| Session | 在終端機查看、停止、重新命名、不通知、分支對話、存成 Markdown |
| Window、Help | 視窗的最小化與縮放；說明文件、快捷鍵、回報問題 |

- 項目固定，現在不能用的變灰（右鍵選單則是直接不列）；移除掉的 extension 的項目不列。
- 有對話框開著時，只有編輯、結束與說明這幾項能按。對話框裡按 Esc 等於按「取消」（下拉選單開著時先關它）；做到一半不能取消的，Esc 也沒有作用。
- Cmd+W 先收掉中間開著的設定、檔案、用量、待處理頁，或網頁與終端機（終端機還有程式在跑會先問）；中間沒有這些時關視窗，App 跟著結束。
