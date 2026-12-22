# Agent Management

在 Mac 上管理多個 repo、worktree 與 Claude Code agent。agent 在背景無頭執行，你看的是每一問與它的回覆；
想親自接手時，才在終端機用 `claude --resume` 打開那段對話。

## 功能樹

- **標題列**（紅黃綠按鈕放在自己的標題列裡）
  - 左右側欄的收合按鈕；右側欄的分頁（文件、搜尋、Git、GitHub、GitLab、待辦、快速指令、核可，選到 session 時多一個「改動」，圖示加文字；放不下時沒選到的只留圖示，滑過顯示名稱）；
    目前的資料夾有項目等你核可時，「核可」圖示上有紅點（右側欄收合時在展開按鈕上），滑過顯示有幾項
  - 依選到的東西出現的動作：開啟 session、開啟終端機（單純的 shell，不是 session）、新增 worktree、設定、用設定的 App 開資料夾；
    選到 session 時是在終端機查看、停止、移除
- **左側欄 Workspaces**：匯入的資料夾、repo、worktree 與 session
  - 匯入：自動找出裡面的 git repo，照資料夾結構巢狀顯示；底下沒有 repo 的資料夾不顯示（匯入的根資料夾除外）。
    標頭的 `＋` 加入資料夾、旁邊的圖示重新整理
  - 拖右邊緣調整寬度，下次開啟照舊
  - 卡片：每一列是一張卡片，沒有邊框與預設底色；左邊有 `tree` 那樣的導引線；點 repo 或資料夾的圖示展開、收合（展開時是打開的圖示）；
    選到的卡片與它的每一層上層各疊一層淡底色，上層蓋住自己底下的所有卡片
  - 搜尋：比對名稱、分支、資料夾名稱、session 標題與 id，符合的連同它們的上層一起顯示
  - 篩選（搜尋框旁的漏斗按鈕，選單分成「顯示範圍」「待辦」「來自 plugin」三組，也可以跟搜尋字一起用；
    「待辦」「來自 plugin」兩組裡選好幾項是「任一項符合」，組與組之間、「顯示範圍」的兩項都是「都要符合」，選了幾項會顯示在按鈕的說明上，底下有「清除篩選」）：
    只顯示 repo、只顯示有 session 的、有未完成的待辦（可再指定類型：待辦／等你決定／等 review／AI 進行中）；
    外部 plugin 可以加自己的選項（例如「有未合併的 MR」）。篩選時全部展開，符合的連同上層資料夾一起顯示
  - 卡片上的資訊（標頭 `⋯` 選單開關）：branch（加上跟上游差幾個 commit，例：`↑2 ↓1`；只跟本機記得的上游比，不會自動 fetch；約半分鐘更新一次，repo 很多時更久）、Agent 狀態（session 的狀態；repo 與 worktree 底下執行中與要處理的數量）、
    MR（GitHub 的 pull request 用你已登入的 `gh`、GitLab 的 merge request 用 `glab` 唯讀查詢，背景查、快取十分鐘，預設關）
  - 右鍵：新增 worktree、重新命名 session、用設定的 App 開資料夾、複製路徑、從清單移除、移除 worktree 或 session 紀錄
  - worktree：「新增 worktree」開對話框選分支名稱與起點；在 worktree 上新增的是 child，可以是別的 repo 的；
    資料夾由本程式管理，固定放在 `~/.local/share/agent-management/worktrees/<repo 相對家目錄的路徑>/<分支>`；
    拖曳可以換位置：放在另一個 worktree 或 repo（可以是別的 repo）的中間是掛進去，放在上下緣是排在它前後；
    移除前先預覽會發生什麼
  - session 用 AI 的圖示標示（目前都是 Claude）
- **中間區**
  - 資料夾、repo、worktree 頁：歷史 session，列出 Claude Code 在這個資料夾做過的對話（包含不是從本程式開的）、
    每段最後一則 AI 回覆的開頭；「接續」納入側欄、「查看」跳到它、「移除」移到垃圾桶。worktree 頁最上面是「掛在」與移除
  - session 頁：一問一頁，上面是你送出的訊息，下面是之後 claude 說的每一段文字（不含工具呼叫與思考），直接讀 Claude Code
    存在磁碟上的對話紀錄，不要求 agent 用特定格式回報。預設停在最新一問；「上一問」「下一問」，或按中間的「第 N／M 問」開彈窗（從最新往回、每一問顯示完整訊息）往回翻，看舊的時候有新回覆不會把你帶走。
    停用「對話分頁」plugin 就只顯示最後一則回覆；
    回覆與你送出的訊息都照 markdown 排版（標題、清單、表格、程式碼、引用），點網頁連結用瀏覽器開；指到 session 資料夾裡檔案的路徑（`src/a.rs`、
    `src/a.rs:12`、相對連結）點了在檔案畫面打開。想看原文就停用「Markdown 回覆」plugin；
    下面的輸入框回覆或追加指示，在背景執行（Enter 換行、Shift+Enter 送出；內容超出時右邊有捲動指示）；
    訊息開頭打 `/` 列出這個資料夾可用的 claude 指令與技能，打 `@` 選檔案（照 `.gitignore` 略過）；
    上下鍵選、Enter 或 Tab 帶入、Esc 關閉（全形 `／`、`＠` 也可以）；
    執行中也能打字送出，訊息排在後面（輸入框上方列出，可以逐則拿掉），這一輪成功後依序送出；失敗、需要確認或停止時留著，
    按送出鈕（或再送一則）接著送；
    輸入區是一張圓角卡片：上面打字，下面一排工具是附加、這個 session 用的模型與 effort（點標籤選，只改這個 session，空的照設定；下一次送出生效）、圓形的送出鈕（送出中與執行中轉圈，不另外寫狀態文字；需要確認、失敗、中斷才在上面標出來）；
    輸入框旁的迴紋針附加檔案或圖片（檔案選擇器，或直接從 Finder 把檔案拖進視窗；不支援貼上圖片），送出時以絕對路徑接在任務後面，所在的資料夾另外開放給 claude 讀；點輸入卡片上任何空白處都會把游標放進輸入框
  - 檔案畫面：檔案內容（一欄行號）或 diff（新舊兩欄），照副檔名語法上色（回覆裡的程式碼區塊照標的語言）；
    App 只帶上色引擎，語言是市集裡的資料型 plugin（`agent-management-plugins` 的 `lang-*`，59 個，一種語言一個，例如 TypeScript、JSON、Dockerfile、`.gitignore` 各自安裝；Shell 含沒有副檔名的 git hook 與看 `#!` 的腳本），沒裝語言就不上色；停用「語法上色」也是全部不上色；長行自動折行（可關，改橫向捲動）；
    標題是相對目前資料夾的路徑（資料夾外的寫完整路徑），不重複 commit 的 hash（上面的標籤已經有），右邊的圖示拷貝完整路徑，太長會換行；
    反白文字（一次一行）會浮出「送到對話框」，在目前 session 的輸入區掛一個 `檔名:行號` 標籤（指著看原文、點叉移除），送出時把 `路徑:行號` 與那段文字接在訊息後面；
    看 commit 時，hash、作者、時間做成標籤放在上面，完整訊息放在下面的 footer；太長的截掉，滑過去看完整內容，點一下拷貝；
    commit 裡每個檔案可以收合；太長的路徑省略前面，停在上面看完整路徑
- **底部狀態列**右邊：
  - 不休眠：點開選「螢幕保持亮」或「螢幕可關閉」，再選一次勾選中的就恢復照系統設定；只在視窗開著時有效（用 `caffeinate`，不改 `pmset`）
  - CPU 使用率：點開看記憶體、磁碟空間與讀寫、網路上下行、電池與耗電，或打開活動監視器
- **底部狀態列**左邊：目前額度的已用比例與重置時間；點一下打開用量頁，看最近 14 天、各模型、各資料夾的用量（讀本機的 Claude Code 對話紀錄，
  含不是從本程式開的）。用量頁最上面是訂閱額度：目前 session（5 小時）與本週已用百分比、重置時間、這段期間本機用掉的 token、
  更新時間與「重新整理」；每一段的條上有一條指示線標出時間已過多少（條比線長就是用得比時間快），並列出下次重置、剩餘時間、本期與時間已過的比例；狀態列只顯示 `session 4% 18:20`、`week 65% 2d4h`（名稱、已用比例、重置時間或剩餘時間），都不列日期。視窗開著時每兩分鐘用 `claude -p /usage` 查一次（不呼叫模型）
- **右側欄**：選到的資料夾、repo、worktree 或 session 的工作目錄；點選的那一列有半透明底色
  - 拖左邊緣調整寬度，下次開啟照舊
  - 文件：可展開收合的檔案樹，照 git 狀態上色；依名稱找、只看有改動的；點檔案在中間欄看內容；
    右鍵新增檔案與資料夾、重新命名、移到垃圾桶；拖曳搬移到別的資料夾（都不蓋掉已有的東西、不動 `.git`）
  - 搜尋：找檔案內容，大小寫與 regex 是輸入框裡的圖示開關，「進階」可以指定或排除路徑 pattern，照 `.gitignore` 略過；
    有結果時右上角切換平行或樹狀顯示。下面一格打要換成的字：「取代」只換列出的第一處（不是 UTF-8 的檔案跳過）、「全部」全換（都先預覽、確認後改寫）。
    開著 regex 時可以帶入原文，寫法跟 VS Code 一樣：`$1`～`$99` 是括號抓到的、`$0` 或 `$&` 是整段、`$$` 是 `$`；`\n`、`\t` 是換行與 Tab；
    `\u$1`、`\l$1` 改首字大小寫，`\U$1`、`\L$1` 改整段。例：搜尋 `get_(\w+)`、取代成 `load_$1`。結果清單直接顯示每一處會變成什麼；沒開 regex 時 `$1` 照字面寫入
  - Git：標題列有「在網頁上開 remote」按鈕（`origin` 或第一個 remote 轉成網頁位址）；上半是衝突、已暫存、改動三區（可個別收合、平行或樹狀顯示，樹狀時能整個資料夾暫存與取消暫存），
    下半是 commit 歷史，中間的線可以拖（「載入更多」往前翻）；點 commit 展開它動到的檔案（樹狀時，只有一個子項目的資料夾併成 `a/b/c.md` 一列，放不下省略前面），點檔案看那個檔案的改動；
    commit 照你的 git 設定簽章與跑 hooks；訊息框旁的星號按鈕用 AI 寫 commit message
  - 待辦：每個資料夾（repo、worktree 各自）一份清單，勾選完成、移除、清除已完成；輸入框下面兩行標籤依「狀態（未完成／已完成）」與「類型」篩選，點一下開、再點一下關（類型選好幾個是任一個符合，符合項目的上層也會留著）
  - 快速指令：存起來的指令，按播放鍵執行；可以只在這個資料夾，或每個資料夾都列出
    - 終端機：開終端機執行，可以勾成功後關閉（失敗時留著看錯誤）
    - 背景：不開終端機，關掉視窗也繼續跑；可以設逾時、失敗重試幾次、能不能同時跑多個、做完跳通知；點開看最後的輸出，可以停止
    - Agent：把一段話交給 agent，新開 session，或送進最上面的 session（沒有就新開，還在跑就排隊）
    - 都可以排程：每隔一段時間、每天、每週的某幾天；可以暫停，錯過的可以選擇補跑一次
  - 核可：agent 要送到外面的事一件一張卡片，核可後才由本程式送出（見「等待核可」）。卡片上有分類、標題、會影響結果的細節（哪個 MR、推送哪個 commit 到哪個分支…）與內容預覽，長的可以展開全文
    - 按鈕：核可、退回（寫了原因就交給提出它的 session 接著改）、編輯（送出前自己改標題與內容）；合併、關閉 MR、發 release 會再問一次；送出後可以打開網頁，沒送成的寫出原因、可以再試
    - 篩選：待核可／已處理，與 GitHub、GitLab、Jira、Git、驗收、提案；選了一個就在下面展開它的細項（開 PR、Review 留言、開單、Android…）
    - 資料夾底下有好幾個資料夾的項目時先列資料夾，可以各自收合；側欄的 repo、worktree 卡片上顯示「待核可 N」
  - 改動（選到 session 時才有）：每次送出訊息前自動存一份快照（git，`refs/agent-management/<session id>/`，不動分支、index 與工作目錄；
    含未追蹤、不含被忽略的檔案；資料夾不是 git repo 就沒有），這裡每一列是一則訊息，點開看那一則訊息到下一則（最後一則到現在）動到的檔案，點檔案在中間看 diff；
    移除 session 紀錄（或它所在的 worktree）時快照一起刪除
- **執行 agent**
  - 在背景無頭執行；沒在 Claude Code 信任過的資料夾改開終端機並帶上任務，讓你確認
  - 在終端機開啟：接手對話（預設用 macOS 的「終端機」，可以換），agent 還在跑時會先停掉
  - 需要你同意的動作（例：執行某個指令）會停下來，在 session 頁按「允許這一次」或「拒絕」
  - agent 還在跑時送的訊息排隊，浮在對話下緣的清單裡一則一列（不推擠對話，超過四則在清單裡捲）：滑過停一下看完整內容與附件，拖曳換順序，鉛筆改內容（Shift+Enter 儲存），叉叉不送。
    Command＋點擊選取或取消一則，Shift＋點擊選取中間全部，單純點一下取消全部選取；有選取時上方出現「合併」（依序合成一則）與「刪除」，拖其中一則會整批一起移
  - 額度用完時停下來（排隊中的訊息留著）；設定 `claude.on_limit = "resume"` 改成背景行程留著等重置，
    之後自動送一句「接著做」（狀態「等額度恢復」，按停止取消；重開機就不會接），排隊中的訊息在它之後送
  - 接續對話時系統提示的前綴保持不變，Claude Code 的快取才會命中
- **設定**：分頁列在右側欄，相關的收在同一組（點標題是那一組的第一頁）：Agent（背景執行、Commit 訊息）、開啟方式（終端機、資料夾與檔案）、
  Workspaces（匯入的資料夾、Worktree）、Plugins（核心 plugin、Git 倉庫、語法上色、主題、市集）、關於；
  切分頁時還沒儲存的改動會留著
  - 主題：全部的顏色（介面、git、diff、語法上色、行內程式碼）都有語意名稱，深色與淺色各一組。預設主題編在程式裡，
    別人的主題是不執行任何東西的資料 plugin（主題頁下面安裝與解除安裝），換了馬上套用，不必重開；沒寫的顏色用預設的。命令列 `theme list｜use｜show`
  - 依資料夾分層：設定頁開著時左側欄只列資料夾與 repo。點一個，改的就是它的設定（存在該資料夾的
    `.agent-management.toml`，git repo 自動排除、不進版本控制）；點空白處回到全域。內層逐項蓋過外層，
    每一項標出是這裡設的還是繼承自哪裡，「恢復繼承」拿掉這一層的值。plugin 的設定只有全域
  - 設定頁沒有大標題；「Agent」與「開啟方式」底下的分頁上方有「目前」與「逐層」兩種檢視：「逐層」是唯讀的表，欄是全域與每一層父層資料夾（加入側欄的資料夾以下每一層都列，再往上只列有設定檔的），格子是疊到那一層為止的值，粗體加底色是那一層自己設的、灰字是繼承來的；命令列是 `config [--dir <資料夾>] table`
  - 資料夾裡的設定檔只有本程式寫的才套用；clone 來的、agent 或你自己手改的會顯示內容，按「信任」才生效
  - Worktree 分頁列出這個層級的 worktree，可以新增、移除
  - Plugins 底下的前四頁各自列出裝好的與市集裡可安裝的；「更新清單」抓本程式自己的市集最新內容，裝好的在它的頁面按「重新安裝」換成新版。
  - 核心 plugin：本程式的功能與一般的市集 plugin，每一個有名稱、說明、tag 與大小（原始碼行數）；依 tag 篩選、搜尋；
    點進去看說明、改它自己的設定。tag 是做 plugin 的人定的，不能改
  - Git 倉庫：GitHub 與 GitLab 是兩個獨立的 plugin，各有自己的側欄 MR、右側欄分頁與命令（`github`、`gitlab`），各自移除或加回
  - 語法上色：裝好的語言，勾幾個一次啟用或解除安裝
  - 核心 plugin 清單最上面是「核心功能」（不能移除的四個），下面是可以移除或換掉的與市集裝的。
  - 清單上可以移除的那幾列有勾選框（可全選），一次移除。內建的移除後從清單拿掉，列到同一頁的「可安裝」，按「安裝」加回；
    市集裝的在這裡是停用，要刪掉檔案到它的頁面按「解除安裝」
  - 移除與加回：歷史對話、補完、送到對話框、文件、搜尋、Git、AI commit message、改動快照、待辦、快速指令、等待核可、GitHub、GitLab、領先與落後、
    用量、系統效能、不休眠都能移除。移除後畫面與背景工作停掉、相關命令拒絕；程式仍在執行檔裡。
    移除快照後送出訊息不再存快照（舊的留著），移除待辦、等待核可後 claude 不再拿到 `todo`、`approval` 技能。
    Workspaces、背景執行、開啟方式、檔案檢視是基本功能，不能移除
  - 市集：管理市集的清單（本程式自己的 `am-plugins` 不列，它的 plugin 直接在上面幾頁管理），加一個放 plugin 的 git repo（`擁有者/repo`、git 網址或本機路徑）；點一個市集，照三類列出它的
    plugin，在這裡安裝、重新安裝或解除安裝。安裝前顯示來源與 commit
    讓你確認；裝的是看到的那個 commit，要更新得按「更新」再重新安裝。外部 plugin 能在狀態列加一格、在側欄卡片加一段字，
    在右側欄放一整個分頁，也能取代一個內建功能（解除安裝時加回）。格式見 [docs/plugins.md](docs/plugins.md)
- **除錯：點選標記**（Cmd+Option+D 開關，Esc 離開；命令列 `ui pick [--off]`）：整個視窗蓋一層，點哪裡就標記哪裡（十字線與圓圈），
  卡片列出那個位置的座標與由外到內的元件（型別、id、位置、大小），在卡片輸入想做的調整按 Enter：
  座標、頁面、元件與你寫的調整整理成一段文字，直接送給開發本程式的 session：側欄裡本程式 repo 第一個 worktree 最上面的那個
  （不管目前選到哪裡；agent 還在跑就排隊）。找不到或送不出去時放進剪貼簿
- **命令列**：視窗做得到的事都有對應命令（含開著的視窗要顯示什麼），方便讓 AI 操作；對照見 [docs/cli.md](docs/cli.md)

## 安裝與使用

需要 [mise](https://mise.jdx.dev/) 與已登入的 [Claude Code](https://claude.com/claude-code)。

```sh
mise trust && mise install
mise run package        # 打包成 Agent Management.app，裝到 ~/Applications
```

命令列版可以做視窗裡的每一件事（含開著的視窗要顯示什麼），方便讓 AI 操作。完整對照見 [docs/cli.md](docs/cli.md)：

```sh
mise run app -- tree --json
mise run app -- new --dir <資料夾> "任務內容"
mise run app -- show <id>
mise run app -- config set claude.permission_mode auto
mise run app -- ui select <路徑>
```

## 設定

左下角的「設定」按鈕打開設定頁、旁邊的「Plugin」直接到 Plugins 底下的分頁，再按一次離開（分頁在右側欄；左側欄點資料夾或 repo 改它自己的設定），`config` 命令，或直接改 `~/.config/agent-management/config.toml`（視窗存檔時保留你寫的註解）。沒有這個檔時全用預設值：

```toml
[terminal]
app = "Terminal"           # App 名稱或路徑
# 自訂指令（不經 shell，{script} 換成啟動腳本）；有這個鍵時取代 app
# command = ["open", "-na", "Ghostty", "--args", "-e", "{script}"]

[claude]
program = "claude"
# model = "opus"
# effort = "high"                 # low、medium、high、xhigh、max；空的照 Claude Code 自己的
permission_mode = "acceptEdits"   # 背景執行時的權限模式
when_denied = "ask"               # 需要確認時：ask 停著等你在 App 裡回答；notice 拒絕後只提醒；terminal 自動開終端機接手（會多送一句、花額度）
on_limit = "notice"               # 額度用完時：notice 停下來，resume 等重置後自動接著做（會花額度）
entrypoint = "default"            # 回報的呼叫端：default 或 agent-management（見「用量與費用」）
extra_args = []                   # 例：["--allowedTools", "Bash(cargo *)"]

[open]
folder = "Finder"
text = "TextEdit"          # 純文字檔（沒指定副檔名的 App 時）；空的照系統預設
diff = ""                  # 之後的檢視功能用

[open.files]               # 副檔名 → App，優先於 text（只能直接改這個檔或用 `config`，設定頁不列）
# md = "TextEdit"

[commit]                   # AI 產生 commit message
model = "haiku"
# prompt = "…"
```

## 用量與費用

2026-12-18 用 Claude Code 2.1.352 量過（`claude` 對本機假 API，數模型請求）：

| 呼叫 | 何時 | 模型請求 |
|---|---|---|
| `claude -p /usage`（查額度） | 視窗開著時每 2 分鐘、打開用量頁、`usage` 命令 | 0 |
| `claude agents --json`、`claude --help` | 送出前、啟動時檢查 | 0 |
| `claude -p /usage`（查指令清單） | 第一次在某個資料夾的輸入框打 `/`、`commands` 命令 | 0 |
| 背景執行 | 你送出訊息時 | 跟直接用 `claude -p` 一樣多；每次多帶約 1300 位元組（附加提示與 `todo`、`approval` 技能的說明） |
| 產生 commit message | 按下按鈕時 | 1（diff 最多約 100 KB） |

會在你沒送訊息時多用額度的（前兩項要自己打開）：

- 額度用完後自動接著做（`claude.on_limit = "resume"`，預設關）：重置後多送一輪，隔了幾小時快取已失效，整段對話要重新寫入快取。
- 需要確認時自動接手（`claude.when_denied = "terminal"`，預設關）：自動開終端機並送一句「請再試一次」。
- agent 用 `todo` 技能記待辦：每次呼叫工具多一次請求（本機紀錄裡約占背景執行請求數的 1%；要求 agent 邊做邊更新會更多）。

**背景執行的 5 小時額度可能扣得比較快。** 多人回報同樣的 token 量，`claude -p`（回報 `sdk-cli`）比互動模式多扣
約 1.5～3 倍的 5 小時額度，週額度不受影響（[claude-code#97074](https://github.com/anthropics/claude-code/issues/97074)，
2026-12-18 時仍開著、沒有官方說明；本程式沒有自己量過倍率）。
`claude.entrypoint = "agent-management"` 改用本程式的名稱回報，回報指出扣法會跟互動模式相同。它用的是沒有文件的環境變數，
如果這個加權是刻意的，改名稱可能被視為規避使用限制（[#107106](https://github.com/anthropics/claude-code/issues/107106) 在問，尚無答覆），
所以預設不開。

本程式不使用 API key。只用訂閱帳號、且沒開 extra usage 時，上面這些只消耗額度，不會多收費；
開了 extra usage，或環境裡有 `ANTHROPIC_API_KEY`（從終端機接手時會沿用），超出的部分才會計費。

## 待辦由 agent 自己填

每個啟動的 claude（背景執行與接手）都會帶一個只在那一次啟動生效的外掛，裡面有 `todo` 技能：agent 發現之後要處理的事會用命令列記到右側欄的「待辦」，
做完再勾掉；不會寫進 `~/.claude`。外掛放在 `~/.cache/agent-management/plugin/`，agent 呼叫的命令列是 `~/.local/share/agent-management/bin/agent-management`
（一支帶著 XDG 環境變數的小腳本），背景執行時自動放行它的 `todo` 指令。Claude Code 的 `-p`（無頭）模式沒有內建的待辦工具（實測 2.1.351），所以沒有直接連它的待辦。
claude 太舊不認得 `--plugin-dir` 時就不帶。

## 等待核可

同一個外掛裡還有 `approval` 技能：除非你明確叫 agent 直接做，它要推送、開 MR、留言、合併、開單時會先用命令列提出，出現在右側欄的「核可」分頁。
agent 只能提出、查看與收回；核可、退回、改字的命令在 Claude Code 裡執行會被拒絕，背景執行也只放行提出與查看。這是防止順手做掉，不是安全邊界：
放行了 `git push`、`gh` 之類指令的 agent 還是能自己做。

| 分類 | 細項 | 核可後 |
|---|---|---|
| GitHub | 開 PR、PR 留言、Review 留言（可以留在某一行）、核准、要求修改、合併、關閉 PR、開 issue、issue 留言、關閉 issue、發 release | 用你已登入的 `gh` 送出 |
| GitLab | 開 MR、MR 留言、核准、合併、關閉 MR、開 issue、issue 留言、關閉 issue | 用你已登入的 `glab` 送出 |
| Jira | 開單、留言、改狀態 | 用你已登入的 [Atlassian CLI](https://developer.atlassian.com/cloud/acli/guides/how-to-get-started/)（`acli`）送出 |
| Git | 推送分支 | 推到 `origin` |
| 驗收 | Android、iOS、Web、桌面、其他 | 只記下通過，不送出任何東西 |
| 提案 | 新功能、改善、計畫 | 交給提出它的 session 開始做，沒有就新開一個（會用額度） |

推送與開 MR 送的是提出當下的 commit，之後又加的不會一起送；不會強制推送。合併只在 MR 還停在卡片上那個 commit 時才做。

## 檔案位置

全部照 XDG，`paths` 命令列出實際路徑：

| 位置 | 內容 |
|---|---|
| `~/.config/agent-management/` | `config.toml` |
| `~/.local/share/agent-management/` | session、匯入的資料夾、待辦、快速指令、等待核可的項目、worktree、市集清單與裝好的 plugin |
| `~/.local/state/agent-management/` | 執行記錄、鎖、版面與搜尋選項、給視窗的命令 |
| `~/.cache/agent-management/` | 啟動腳本與外掛、市集 repo 的複本、plugin 建置暫存 |

## 已知限制

- AI 產生 commit message 會把 diff（有暫存就只送暫存的，最多約 100 KB）與最近的標題送給 Claude，每按一次用掉一次額度。
  結果會取代訊息框裡原本的內容。
- 取代直接改寫檔案，沒有復原；略過不是 UTF-8、二進位與超過 2 MB 的檔案。
- 歷史只列目前分支看得到的 commit，沒有分支線圖；merge 只顯示跟第一個父節點的差異。
- Git 分頁沒有「捨棄改動」與 push。
- 搜尋的 regex 不支援 lookaround 與反向參照；略過二進位檔與超過 2 MB 的檔案，最多列 2000 處。
- 中間欄只能看，不能編輯（沒有文字編輯器，也沒有引入編輯器相關的依賴）；超過 2 MB 的檔案與超過 5000 行的部分不顯示。
- 一般資料夾（不在 repo 裡）沒有 git 狀態，即使裡面有多個 repo。
- 刪除檔案是移到垃圾桶，用系統的 `/usr/bin/trash`；沒有這個指令的舊 macOS 上會拒絕，不做永久刪除。
- 歷史 session 靠 Claude Code 存在 `~/.claude/projects/` 的紀錄（只讀），標題取第一則使用者訊息；超過 30 段的舊對話不列。
- MR 支援 GitHub 與 GitLab（含自架），要先 `gh auth login`／`glab auth login`；沒裝、沒登入、沒有對應的 remote 或連不上時就不顯示，
  不會報錯。用哪個工具看 remote 的主機名稱，名稱裡沒有 `github`／`gitlab` 的自架主機兩個 plugin 都會試。
- 沒有「編輯」選單：輸入框的 Cmd+C/V/X/A/Z 由輸入框自己處理（右鍵選單做同樣的事）。
- 只支援 Claude Code。
- **外部 plugin 分三級**，安裝前會顯示：「資料」只有一個定義檔（例如語法上色的語言），不執行任何東西；「沙箱」在 macOS
  沙箱（`sandbox-exec`）裡建置與執行，只有安裝時你同意的權限；「完全信任」只有建置在沙箱裡，**執行時不受限制**，
  要另外勾選（命令列是 `--trust`，在 Claude Code 裡下會被拒絕）。plugin 可以宣告依賴別的 plugin：資料型的會一起裝，
  會執行程式的要你自己裝；有人依賴的不能解除安裝。沙箱也不是萬無一失：
  有「讀檔」加「連網」就能把讀到的內容送出去，有「寫檔」就能改你之後會執行的程式碼。只加信得過的市集。建置要裝好 Rust（`cargo`）。
- 外部 plugin 能放狀態列、側欄卡片與右側欄分頁（輸入框加一串列，點一列可以在中間欄開檔案）；中間區畫面還不能換。
  外部分頁沒有右鍵選單與拖曳，也不會自己定時更新：換資料夾、點擊、打字時才重問。
- 文字可以選取、拷貝：說明文字、session 頁、設定頁整段可選；檢視區一次選一行，跨行選取還沒做。側欄與檔案樹的列是點選用的，不能選字。
  排版過的回覆一次只能在一段裡選取。
- 背景執行需要確認時（預設 `claude.when_denied = "ask"`）：session 變成「等你確認」，session 頁列出完整的指令與
  「拒絕」「允許這一次」，命令列是 `approve`、`deny`。沒回答就一直停著（按停止取消），不會自己放行或拒絕；
  沒有系統通知。哪些動作要問照 Claude Code 的權限模式（`acceptEdits` 下改檔、`git status`、`ls` 不問）。
  要少被問，用 `extra_args` 的 `--allowedTools` 放行，或改 `permission_mode`。改成 `notice` 是直接拒絕、只提醒，
  `terminal` 是拒絕後自動開終端機接手。
- 信任紀錄讀 `~/.claude.json`：git repo（含它的 worktree）看主 repo 有沒有信任過，不繼承上層資料夾；讀不出來時直接背景執行。
- 在終端機裡的對話，最後一則回覆要等 Claude Code 把對話寫進磁碟才看得到。
- 資料很多時（數千個 repo、上萬個 session）掃描要幾秒，狀態更新變慢；數字見 [bench/README.md](bench/README.md)。
- 視窗裡不能移除有未 commit 改動的 worktree，要用 `worktree rm <路徑> --apply --force`。
- 有 child worktree、有 session 正在使用，或資料夾裡面還放著別的 worktree 時不能移除（後者 `--force` 也不行；
  只認得同一個 repo 的與匯入範圍裡的，其他 repo 手動開在裡面的認不出來）。移除前會列出要刪的東西：裡面的 session 紀錄與快照、
  被 git 忽略的檔案（例：`.env`、build 產物）會一起刪掉。
- 父子關係與順序只是整理方式，拖曳不會搬動磁碟上的資料夾；拖曳時清單不會自動捲動，要換到看不到的地方用 worktree 頁的「掛在」。child 不會帶著父 worktree 未 commit 的改動，agent 也只在自己的工作目錄裡工作。
  同一個 repo 的 child 預設從父分支開，其他從該 repo 的 `HEAD`。
- 快速指令的排程只有視窗開著時會跑（要在視窗關著時跑，可以自己用 cron 之類的定時執行 `quick due`）；時間誤差約 10 秒。
  「成功後關閉終端機」對 macOS 的「終端機」第一次可能要你允許自動化；其他終端機 App 照它自己的設定決定指令結束後關不關。
  排程交給 agent 的話跟平常送出一樣用你的額度。
- 核可：GitLab 與 Jira 的送出沒有對真的服務測過（只檢查組出來的指令）；「太久沒有回應」（一個步驟 5 分鐘）或送到一半程式被關掉時不知道有沒有送出，
  卡片會請你先到網站上看。Jira 的內容以純文字送出。側欄選到的資料夾沒有項目時沒有紅點，也沒有系統通知。已處理的留最近 200 項。
- 同一個資料夾可以開多個 session，同時改檔會互相干擾。
- 只有匯入範圍內 repo 的 worktree 會出現在樹裡；別處的 session 列在「其他」。
- 掃描最多往下 6 層，略過隱藏資料夾、`node_modules`、`target`、`Library`。用命令列改過的結構，視窗要按「重新整理」。
- 除了 macOS 的「終端機」，其他終端機 App 的開啟方式沒有實測過。

## 授權

MIT（見 [LICENSE](LICENSE)）。

視窗介面用 [Slint](https://slint.dev/) 建置，依 Slint 的 Royalty-free License 使用；
MIT 授權只涵蓋這個 repo 的程式碼。條款見 [slint.dev/terms-and-conditions](https://slint.dev/terms-and-conditions)。
