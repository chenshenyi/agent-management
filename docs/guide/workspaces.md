# Workspaces 與 worktree

左側欄把散在各處的 repo、worktree 與 session 排成一棵樹，哪個 agent 在跑、哪個在等你，看一眼就知道。

![左側欄：兩個 repo 底下的 worktree 與 session，標著 MR、待核可、執行中與等你確認](../images/worktrees.png)

## 匯入資料夾

按標頭的 `＋` 加入資料夾，程式會找出裡面的 git repo，照資料夾結構巢狀顯示。底下沒有 repo 的資料夾不顯示（匯入的根資料夾除外）。
旁邊的圖示是重新整理：用命令列改過的結構要按它才會出現。

掃描最多往下 6 層，略過隱藏資料夾、`node_modules`、`target`、`Library`。只有匯入範圍內 repo 的 worktree 會出現在樹裡；別處的 session、網頁與終端機列在「其他」。

## 卡片

每一列是一張卡片，左邊有 `tree` 那樣的導引線。點 repo、資料夾或 worktree 的圖示展開、收合；圖示分三種樣子：空心是底下沒有東西、裡面實心是收著、打開的是展開著。選到的卡片與它的每一層上層各疊一層淡底色，看得出自己在哪裡。
session 用 AI 的圖示標示（目前都是 Claude）。拖側欄的右邊緣調整寬度，下次開啟照舊。

卡片上可以顯示這些資訊，從標頭的 `⋯` 選單開關：

- **branch**：加上跟上游差幾個 commit，例：`↑2 ↓1`。只跟本機記得的上游比，不會自動 fetch；約半分鐘更新一次，repo 很多時更久。
- **Agent 狀態**：session 的狀態；repo 與 worktree 顯示底下執行中與要處理的數量。
- **MR**（預設關）：GitHub 的 pull request 用你已登入的 `gh`、GitLab 的 merge request 用 `glab` 唯讀查詢，在背景查，[留十分鐘](review.md#多久重查一次)，重查好之前先顯示上一次的。

有[備註或狀態](#備註與狀態)的 repo 與 worktree 顯示在第二行。有項目等你核可時，repo 與 worktree 的卡片上另外顯示「待核可 N」。

## 搜尋與篩選

搜尋比對名稱、分支、資料夾名稱、session 標題與 id、網頁與終端機的標題，符合的連同它們的上層一起顯示。

搜尋框旁的漏斗按鈕是篩選，可以跟搜尋字一起用，選了幾項會顯示在按鈕的說明上，底下有「清除篩選」：

| 組 | 選項 | 同一組選好幾項 |
|---|---|---|
| 顯示範圍 | 只顯示 repo、只顯示有 session 的 | 都要符合 |
| 待辦 | 有未完成的待辦，可再指定類型（待辦／等你決定／等 review／AI 進行中） | 任一項符合 |
| 狀態 | 用到的[狀態](#備註與狀態) | 任一項符合 |
| 來自 extension | 外部 extension 加的選項，例如「有未合併的 MR」 | 任一項符合 |

組與組之間都要符合。篩選時全部展開，符合的連同上層資料夾一起顯示。

## 快速跳轉

不用離開鍵盤；不記得快捷鍵時，側欄搜尋框旁的放大鏡列出同樣三項：

| 快捷鍵 | 找什麼 |
|---|---|
| Cmd+K | 側欄裡的資料夾、repo、worktree、session、[網頁](open/web.md)、[終端機](open/terminal.md)，收合起來的也找得到 |
| Cmd+P | 選到的資料夾裡的檔案；有改動的排前面 |
| Shift+Cmd+F | [對話裡說過的話](sessions.md#搜尋對話) |

這幾組按鍵可以在[設定的「快捷鍵」](settings.md#快捷鍵)改。

打幾個字，空白隔開的每個字都要出現，不分大小寫，名稱以它開頭的排最前面。Cmd+P 打 `/` 時比對整個路徑。
上下鍵選、Enter 打開、Esc 關掉。一次最多列 200 筆。開著別的對話框時不會跳出來。

不想要的話在 [Extensions](extensions.md) 移除「快速跳轉」或「搜尋對話」。

## 右鍵選單

側欄資料夾、repo、worktree 的選單由上而下是：新增 worktree、用設定的 App 開資料夾、複製路徑；備註與狀態；Restack（worktree，見 [Git](review.md#git)）、清理 worktree（repo）、從清單移除、移除 worktree。
session 是重新命名、不通知、分支對話、存成 Markdown，最後是移除紀錄。網頁那一列是用瀏覽器開啟、拷貝網址、關閉；終端機那一列是用終端機 App 開啟、關閉。
這一列用不到的項目不列，移除與刪除排在最後、用紅字。

整個 App 的右鍵選單與「⋯」操作相同：

- 右鍵開在游標處，「⋯」開在按鈕下方；靠近視窗右緣或下緣時往左、往上翻，比視窗高的可以捲。
- 上下鍵移動、Enter 執行、左右鍵進出子選單、打開頭的字母跳到那一項；Esc 或點選單外面關掉，焦點回到原來的地方。
- 輸入框按右鍵是還原、重做、剪下、拷貝、貼上、全選，反白的文字保留。

## Worktree

讓每個 agent 在自己的 worktree 裡工作，同時開好幾個也不會互相改到檔案。（同一個資料夾也可以開多個 session，但同時改檔會互相干擾。）

- **新增**：「新增 worktree」開對話框選分支名稱與起點。在 worktree 上新增的是它的 child，可以是別的 repo 的。
  同一個 repo 的 child 預設從父分支開，其他從該 repo 的 `HEAD`。child 不會帶著父 worktree 未 commit 的改動。
- **位置**：資料夾由本程式管理，固定放在 `~/.local/share/agent-management/worktrees/<repo 相對家目錄的路徑>/<分支>`。
- **換位置**：拖曳到另一個 worktree 或 repo（可以是別的 repo）的中間是掛進去，放在上下緣是排在它前後；也可以用 worktree 頁最上面的「掛在」（[資料夾頁](sessions.md#資料夾頁與歷史-session)）。
  父子關係與順序只是整理方式，不會搬動磁碟上的資料夾，agent 也只在自己的工作目錄裡工作。拖曳時清單不會自動捲動，要換到看不到的地方用「掛在」。
- **移除**：先預覽會發生什麼。分支會留著；裡面的 session 紀錄與快照、被 git 忽略的檔案（例：`.env`、build 產物）會一起刪掉。

### 新 worktree 的準備步驟

新的 worktree 只有進了版本控制的檔案。在「設定 › Workspaces › Worktree」可以替全部 repo 或某一個 repo（左側欄點它）設定，新增時照做：

| 設定 | 做什麼 |
|---|---|
| 要複製的檔案（`worktree.copy`） | 從 repo 複製，例：`.env`。一行一個路徑，相對 repo 根目錄，也可以是資料夾 |
| 要共用的資料夾（`worktree.share`） | 用符號連結指回 repo，例：`node_modules`。改一邊等於改全部；分支之間相依套件不同時改用下面的指令安裝 |
| 要跑的指令（`worktree.command`） | 用你的 shell 在新的 worktree 裡背景執行，例：`npm install`。可以多行 |

- worktree 已經有的檔案不覆蓋；repo 沒有的、指到 repo 外面的略過並說明原因。被 `.gitignore` 忽略的資料夾共用之後，連結也會加進本機的排除清單。
- 指令的狀態顯示在 worktree 頁最上面，失敗時附輸出的最後幾行，可以停止、再跑一次。命令列是 `worktree setup <路徑> [--run｜--stop]`。
- 不等指令跑完就能開 session；agent 太早開始時可能還沒裝好。
- 寫在 repo 的 `.agent-management.toml` 而不是你在本程式裡設定的，要先在設定頁[按「信任」](settings.md#每個資料夾自己的設定)才會照做，內容改了要再信任一次。

### 備註與狀態

repo 與 worktree 的卡片上可以留一行備註、標一個狀態。定時工作或腳本做完時用它留一句結果，不必打開 session 就看得到：

```sh
agent-management worktree note <路徑> "測試全過" --unread
agent-management worktree status <路徑> merged
agent-management tree --only status:merged
```

- 帶 `--unread` 的備註前面有一個圓點，點那張卡片就算看過。放不下時省略結尾，換行會變成空白。
- 狀態有哪些由你在「設定 › Workspaces › Worktree」列出（`worktree.statuses`，一行一個），沒列的不能標；用到的狀態會出現在篩選裡。
- 你自己用右鍵的「備註…」「狀態…」改。agent 要改得先[放行](together.md#先放行) `worktree note`、`worktree status`。
- 移除 worktree 時一起清掉。本程式不會依 MR 自動換狀態。

### 清理用不到的 worktree

「設定 › Workspaces › Worktree」的「清理…」列出可以收掉的 worktree，勾選後一次移除，預設一個都不勾。左側欄點了某個資料夾時只找它底下的 repo。
主畫面的側欄對 repo 按右鍵選「清理 worktree…」是同一個視窗，只找那一個 repo 的。

- 要同時符合：內容都已經在預設分支裡（squash、rebase 合併的也認得）、沒有未 commit 的改動、多久沒動過（預設 14 天，可以改成不限、7 或 30 天）。
- 每一個都先列出會一起刪掉的 session 紀錄與被忽略的檔案；分支會留著。
- 有 session 在用、有 child、準備步驟還在跑、用 `git worktree lock` 鎖住、沒有分支（detached）的不列。
- 沒有 commit 過任何東西的 worktree 也算已合併。合併之後同一處又被改過的可能認不出來，照樣一個一個移除。
- 只跟本機記得的遠端比，不會先 fetch。按下移除時每一個會再檢查一次，列出之後又動過的不移除。

### 不能移除的情況

- 有 child worktree，或有 session 正在使用。
- 資料夾裡面還放著別的 worktree，`--force` 也不行。只認得同一個 repo 的與匯入範圍裡的，其他 repo 手動開在裡面的認不出來。
- 準備步驟的指令還在跑，或 AI review 還沒做完。
- 有未 commit 的改動。視窗裡不能移除，要用 `worktree rm <路徑> --apply --force`。

## 用 jj（Jujutsu）管理的 repo

支援的是**跟 git 共用同一個 repo（colocated，`jj git init --colocate`）** 的 jj repo：資料夾裡同時有 `.git` 與 `.jj`。

**不支援 jj workspace**：`jj workspace add` 開出的資料夾沒有 `.git`，側欄認不得。要平行工作請用這裡的 [Worktree](#worktree)（git worktree）；jj 看得到那裡做的 commit，worktree 裡沒有 `.jj`，照一般的 git repo 使用。

顯示（extension「Jujutsu」，移除後照一般 git 顯示）：

- 側欄的 repo、Git 分頁的「分支」那一行寫「bookmark · jj change id」。jj 平常讓 git 停在 detached HEAD，所以分支用離目前最近的 bookmark；GitHub、GitLab 的 MR 標籤與分頁也照它找。
- 要找得到 `jj` 執行檔（照你登入 shell 的 `PATH`）。找不到就照 git 的寫法，並註明要安裝 jj。
- 讀取帶 `--ignore-working-copy`：不快照工作目錄、不寫 operation log。代價是剛在別處用 git 做的事，要等你下一次執行任何 jj 指令，bookmark 與 change id 才跟上。
- 文件分頁跟 `.git` 一樣不列 `.jj`，也不能在那裡改名、移到垃圾桶。
- 命令列 `git status --json` 多一個 `jj: {bookmarks, change}`，`tree --json` 的 repo 多一個 `jj`。

擋下來的操作：HEAD 是 detached 時，下面這些用 git 做會讓 jj 那邊多出重複或沒有 bookmark 的變更，App 與命令列都拒絕並說明。這個保護跟 extension 無關，移除了也在。

| 要做的事 | 改用 |
|---|---|
| commit | `jj commit -m <訊息>` |
| 改寫最後一個 commit（amend） | `jj squash`；只改訊息 `jj describe @-` |
| 切換分支 | `jj new <bookmark>` |
| 開分支並切過去 | `jj bookmark create <名稱> -r @-`（只建分支、不切過去的可以直接做） |
| 合併 | `jj new @- <bookmark>` |
| 收回最後一個 commit | `jj squash --from @- --into @` |
| 做一個相反的 commit | `jj revert -r <commit> -B @` |
| [Restack](review.md#git)（把分支接到父分支最新的 commit） | `jj rebase -b @ --onto <父分支>` |
| 推送、拉取 | `jj git push`、`jj git fetch` 再 `jj rebase -b @ --onto <bookmark>@origin` |

暫存、捨棄改動、收起來（stash）、改動快照與還原、抓取照常可用。注意：

- agent 或終端機裡直接執行的 git 指令擋不到，可以在 repo 的 `CLAUDE.md` 寫明要用 jj。
- jj 自己做的 commit 不會[連回對話](review.md#commit-是在哪一問做的)（reflog 裡是「export from jj」）。
- `git clean -xdf` 會連 `.jj` 一起刪掉（App 不執行它）。

## 清理開發產物

右側欄的「清理」分頁（預設收在「⋯」）找出開發工具留下、可以重新產生的東西，量各佔多少，勾選後移到垃圾桶。打開時自動分析，之後按「再分析一次」才重跑。

| 範圍 | 看哪裡 |
|---|---|
| 這個資料夾 | 選到的 repo 與它所有的 worktree；選到的不是 repo 時，是底下匯入的每一個 repo |
| 全部 repo | 匯入的全部 repo 與 worktree |
| 用戶資料夾 | Cargo、npm、pnpm、Yarn、Bun、pip、uv、Go、Gradle、Maven、Homebrew、CocoaPods、Xcode 等工具的快取，加上 `~/.cache` 裡其他的 |

專案裡的以 git 為準：被忽略的才列（包含全域的忽略規則與 `.git/info/exclude`），進了版本控制的檔案不會出現。被忽略不代表可以刪，所以再分成兩種：

- **認得的**：名稱對、旁邊也有那個工具的檔案（`target` 旁邊有 `Cargo.toml`、`node_modules` 旁邊有 `package.json`），或裡面有標準的快取記號 `CACHEDIR.TAG`。它與它的專案 7 天沒動過就先勾好。
- **不認得的**（前面有問號）：可能是產物，也可能是只有這裡有的資料。不會先勾，勾了在確認時會另外警告。

每一列有一條長條比大小。上面寫選了多少、全部多少，旁邊就是「移到垃圾桶…」；「認得的」標題前面的框一次全選或全不選。

點一列看它為什麼可以清、清了怎麼再產生、最後什麼時候改過；右鍵可以在 Finder 顯示。工具的位置用環境變數改過的（`CARGO_HOME`、`GOMODCACHE`、`XDG_CACHE_HOME` 等）照改過的找，但只列家目錄裡面的。

安全的規則：

- **只移到垃圾桶**，不永久刪除。清空垃圾桶之後空間才會空出來。
- **移走之前每一個都重新檢查**：列出之後不再被忽略、有檔案進了版本控制、兩分鐘內還在寫的，都不移走並說明原因。
- **不能選的**：裡面有 git repo 或 worktree 的（套件工具自己下載的不算）、有 agent 正在裡面背景執行的。符號連結不列。
- **不會先勾的**：被別的 worktree 用連結共用的、Maven 的本機套件、JetBrains 的快取（裡面有本機歷史）、Hugging Face 的模型。
- 小於 1 MB 的（`.env`、`.DS_Store`）不列，只說有幾個。

限制：大小是大約的，跟別處共用內容的檔案（硬連結、APFS 複本）清掉不會空出那麼多。不看工具的主程式與工具鏈（rustup、elan、mise 裝的）、Docker、模擬器裝置與 Xcode 的 Archives；不是 git repo 的專案不看。
命令列是 `cleanup`，見 [cli.md](../cli.md)。

## 模擬器

iOS 或 Android 專案、而且電腦有工具時，右側欄多一個「裝置」分頁，兩家的裝置列在一起（React Native、Flutter 的 `ios/`、`android/` 也認得）。
iOS 需要完整的 Xcode（只有 Command Line Tools 沒有 `simctl`）；Android 需要 Android SDK 的 `adb` 與 `emulator`（找 `PATH`、`ANDROID_HOME`、`~/Library/Android/sdk`）。
本程式不安裝這些，也不建立模擬器。

- **一個 worktree 一台**：同一個 App 的兩個版本裝在同一台會互相蓋掉。第一次按「開始」就記下；別的 worktree 在用的那台不能拿。沒指定時挑一台關著的，不動你正開著的。
- **只關自己開的**：「關機」只出現在本程式開的那台；你自己開的可以用，但不會被關掉。
- **按鈕**：沒開的是「開始」；開著的是「顯示模擬器視窗」（畫面在模擬器自己的視窗看，不在本程式裡；只是看，不會變成這個 worktree 的）。安裝、啟動、開連結、截圖在右鍵選單與「⋯」。
- **agent**：背景執行時列出與截圖不必問，開機、安裝、啟動、開連結、關機照你的權限規則問。做完可以附截圖提出[驗收卡片](approvals.md#附截圖)。

iOS 與 Android 各是一個 [extension](extensions.md)，可以各自移除。

限制：模擬器的操作只用假的 `xcrun`、`adb`、`emulator` 測過，沒有在真的 Xcode 與 Android SDK 上跑過。只列模擬器，不列接上的實機；要在實機上試的用[實機驗收](approvals.md#實機驗收)排進清單。
叫出 Android 模擬器的視窗靠「系統事件」，第一次 macOS 會要求授權；失敗時請從 Dock 切過去。

## 規模

資料很多時（數千個 repo、上萬個 session）掃描要幾秒，狀態更新變慢；數字見 [bench/README.md](../../bench/README.md)。
