# 設定

左下角的「設定」按鈕打開設定頁，旁邊的「Extensions」直接到 Extensions 底下的分頁，「快捷鍵」列出視窗裡能用的按鍵，也在那裡[改](#快捷鍵)；再按一次離開。側欄窄的時候「快捷鍵」與「Extensions」依序只顯示圖示。
改了就存，沒有儲存鈕：選項、還原與選 App 按了馬上存，文字欄位在離開欄位或按 Enter 時存。存不進去的（例如格式不對）會在[狀態列](usage.md#狀態列中間)說原因並留著你打的字，
離開設定頁時問要不要放棄。用 Cmd+Q 直接結束時，還沒離開的那一格不會存。

也可以用 `config` 命令，或直接改 `~/.config/agent-management/config.toml`（視窗存檔時保留你寫的註解）。

檔案裡有不認得的設定（打錯字，或別的版本寫的）時略過那幾項，其餘照常生效，設定頁上方列出略過了哪些、在哪個檔；`config unknown` 列出同樣的內容。
打錯名稱因此不會被擋，只看得到這個提示。認得但值不對的（例如該是文字卻寫數字）不套用，並說明是哪一項：`config.toml` 整份不套用，資料夾的設定檔只略過那一層。

分頁列在右側欄，相關的收在同一組。只展開目前這一組，其他只列組名；點組名展開它並打開第一頁：Agent（背景執行、可以直接做的事、Commit 訊息）、[Claude Code](claude-code.md)（版本與登入、Claude Code plugin、技能、MCP 伺服器）、開啟方式（終端機、資料夾與檔案）、
Workspaces（匯入的資料夾、Worktree、Merge requests）、[Extensions](extensions.md)（核心 extension、Git 倉庫、語法上色、主題、語系、市集）、快捷鍵、關於。

清單上方的搜尋框找分頁、設定與 extension：名稱、說明、代號（例：`claude.model`）與英文原文都算，打幾個字就要全部出現。
點一項（或按 Enter 開第一項）跳過去，是設定就標出那一列並捲到看得到。改某個資料夾時只找資料夾能改的。命令列是 `config search <字>…`。

改過的設定右邊有還原圖示，按了回到預設值；沒改過就沒有。

「背景執行」分成模型、權限、額度用完時、進階四個小節。進階平常收著，點標題展開；裡面有改過的會寫出幾項。

「資料夾與檔案」最下面可以照副檔名指定 App：打副檔名、選 App 就加進目前改的層級，上層指定的看得到但要到那一層才能移除。

「關於」寫版本，並列出設定檔、資料、狀態與紀錄、快取、新 worktree 各放在哪裡，可以在 Finder 顯示；命令列是 `--version` 與 `paths`。

Worktree 分頁有[新 worktree 的準備步驟](workspaces.md#新-worktree-的準備步驟)，下面列出這個層級的 worktree，可以移除；新增在主畫面的標題列。

## 全部的設定

沒有設定檔時全用預設值：

```toml
[terminal]
open_in = "app"            # 接手 session、登入開在哪裡：app 是下面的 App，window 是這個視窗裡的終端機；快速指令一律先開在視窗裡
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
entrypoint = "default"            # 回報的呼叫端：default 或 agent-management（見「用量、費用與狀態列」）
extra_args = []                   # 例：["--allowedTools", "Bash(cargo *)"]

[agents]
# allow = ["send", "wait"]        # agent 不問就能用的指令，見「session 之間派工與回報」

[open]
folder = "Finder"
text = "TextEdit"          # 純文字檔（沒指定副檔名的 App 時）；空的照系統預設

[open.files]               # 副檔名 → App，優先於 text
# md = "TextEdit"

[worktree]                 # 新 worktree 的準備步驟，路徑相對 repo 根目錄
# copy = [".env"]
# share = ["node_modules"]
# command = "npm install"

[merge]                    # 核可合併之前要符合的
# requires = ["reviewer", "approval", "checks"]

[gitlab]                   # 名稱裡沒有 gitlab 的自架 GitLab
# hosts = ["git.example.com"]

[commit]                   # AI 產生 commit message
model = "haiku"
# prompt = "…"
```

介面的語言也在這個檔：`[appearance]` 的 `language` 是 `default`（英文）或語系 extension 的名稱，`[plugins.locales]` 是各 extension 自己的語言；
平常在「語系」分頁與 extension 頁上改，見 [extensions](extensions.md#語系)。

### 快捷鍵

左下角的「快捷鍵」頁列出全部的按鍵。有框的可以改：點一下、按住 Cmd 再按新的鍵，馬上生效；按 Esc 不改。
指著那一列時右邊的 × 是不用快捷鍵，改過的那一列是恢復預設；右上角可以全部恢復。

- 一定要有 Cmd，可以再加 Shift 或 Option；Shift 只能跟字母一起用。
- 已經有別的動作在用的按鍵不收，會說是哪一個；先把那一個改掉。只在改檔案時或看網頁時有效的，可以用同一組。
- 灰色的不能改：送出、換行、上下鍵這類打字時的按鍵，與拷貝、貼上、全選、還原。
- 按鍵照鍵盤配置認字母，[Dvorak - QWERTY ⌘](README.md#選單列) 也是。

存在 `config.toml`，只記改過的，空的是不用快捷鍵；也可以用 `shortcuts set`（見 [命令列](../cli.md)）：

```toml
[shortcuts]
new-session = "Cmd+N"
pick = ""
```

### agent 不能改的設定

claude 執行的指令可以用 `config` 改一般設定（例如模型），但下面這些會放寬它的權限或換掉要執行的程式，在 Claude Code 裡執行會被拒絕，要你自己在視窗或終端機改：

- `claude.permission_mode`、`claude.when_denied`、`claude.program`、`claude.extra_args`
- `terminal.open_in`、`terminal.app`、`terminal.command`、`open.folder`、`open.text`、`open.files.*`、`worktree.command`
- `merge.requires`
- 信任資料夾的設定檔（`config trust --yes`）

## 每個資料夾自己的設定

設定頁開著時左側欄只列資料夾與 repo。點一個，改的就是它的設定；點空白處回到全域。

- 存在該資料夾的 `.agent-management.toml`，git repo 自動排除、不進版本控制。
- 內層逐項蓋過外層，這裡設的項目標「● 設在這個資料夾」，沒標的是繼承來的（值從哪一層來看「逐層」）；還原圖示（恢復繼承）拿掉這一層的值。extension 的設定只有全域。
- 選項是代號的下拉選單顯示名稱，旁邊淡色寫代號；設定檔與命令列寫的是代號。說明超過兩行的先收成一行，按「更多」看全部。視窗窄的時候控制項排到說明下面。
- 「Agent」與「開啟方式」底下的分頁有「目前」與「逐層」兩種檢視。「逐層」是唯讀的表：欄是全域與每一層父層資料夾（加入側欄的資料夾以下每一層都列，再往上只列有設定檔的），格子是疊到那一層為止的值，粗體加底色是那一層自己設的、灰字是繼承來的。命令列是 `config [--dir <資料夾>] table`。
- **信任**：只有本程式寫的設定檔才套用。clone 來的、agent 或你自己手改的會顯示內容，按「信任」才生效。跟 [Claude Code 信不信任這個資料夾](sessions.md#信任資料夾)無關。

## 檔案位置

全部照 XDG，`paths` 命令列出實際路徑：

| 位置 | 內容 |
|---|---|
| `~/.config/agent-management/` | `config.toml` |
| `~/.local/share/agent-management/` | session、匯入的資料夾、待辦、快速指令、書籤、等待核可的項目、worktree、市集清單與裝好的 extension |
| `~/.local/state/agent-management/` | 執行記錄、鎖、版面與搜尋選項、給視窗的命令 |
| `~/.cache/agent-management/` | 啟動腳本與外掛、市集 repo 的複本、extension 建置暫存 |

這四個資料夾只有你自己的帳號能讀。

你核可過[視窗關著時也跑](tasks.md#排程)的排程，另外在 `~/Library/LaunchAgents/` 各有一個 `io.github.agent-management.quick.<代號>.plist`；macOS 只認這個位置。取消或刪除指令時拿掉。

例外是[網頁](open/web.md)的 cookie 與快取：由 macOS 的 WebKit 存在 `~/Library/` 底下，位置不能改；用「清除網站資料…」刪除。

格式見 [formats.md](../formats.md)。
