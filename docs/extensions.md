# extension 結構

extension 是本程式的擴充功能，跟 Claude Code 的 plugin 無關；程式碼、設定檔與 `plugin.json` 裡叫 plugin 的就是它。

要寫一個，照市集 repo 裡的 [`create-extension` skill](https://github.com/chenshenyi/agent-management-plugins/blob/main/.claude/skills/create-extension/SKILL.md)；這一頁是結構與協定的細節。

目標：核心維持「管理 repo、worktree、session」；終端機、編輯器等是可拿掉的 extension，用 Rust 寫。

## 別人怎麼做（2026-12-18 查閱）

| 專案 | 機制 | 語言 | 可以學的 |
|---|---|---|---|
| [Zed](https://zed.dev/docs/extensions/developing-extensions) | 宣告檔加 WASM（`wasm32-wasip2`） | Rust | 多數擴充只要宣告，不必寫程式 |
| [Zellij](https://zellij.dev/documentation/plugins) | WASM／WASI | 官方只支援 Rust | 自己的介面就是用 extension 做的 |
| [Lapce](https://docs.lapce.dev/development/plugin-development) | WASI | 能編成 WASI 的語言 | 用 `volts` 發佈 |
| [Helix PR #8675](https://github.com/helix-editor/helix/pull/8675) | 內嵌 Steel（Scheme），查閱時仍是草稿 | Scheme | 引擎藏在 trait 後面，可以換 |
| [Nushell](https://www.nushell.sh/contributor-book/plugins.html) | 獨立行程，stdio 傳 JSON／MsgPack | Rust crate 或自己實作協定 | 宣告指令簽名，說明與補全自動產生 |
| [Extism](https://github.com/extism/extism) | WASM 框架 | 多語言 | 包好的主機端 |
| [abi_stable](https://docs.rs/abi_stable/latest/abi_stable/) | 動態函式庫 | 只有 Rust | 能載入、不能卸載 |

## 本專案的限制

- **Slint 在建置時編成一個 `AppWindow`。** 執行時嵌入別人的元件要用 `ComponentContainer`，1.19.1 裡它是實驗功能，
  `ComponentFactory` 標著「不小心公開的」。不能當地基。
- **Slint 型別不能跨動態函式庫，`unsafe_code` 是 deny。** 所以不走 dylib。
- **畫面編成一個 crate（`am-ui`）。** 內建功能的 crate 不依賴它，才不會改一點畫面就全部重編。
- **一個視窗只有一個 winit 事件入口**（`gui/native.rs`）。事件由主程式分派，extension 不自己註冊。
- **視窗與命令列一一對應。** extension 的操作只能註冊一次，兩邊都從它產生。
- **依賴與執行檔大小**：關掉的 extension 不能把 `ropey` 之類的帶進建置（「終端機」例外：它要中間欄與沙箱外的 PTY，所以內建在主程式）。

## 做法：內建與外部

| | 內建 | 外部（從市集安裝） |
|---|---|---|
| 形式 | 本程式裡的功能，登記在 `src/model/plugins/catalog.rs`，資料與規則多半在 `crates/features/` | git repo 裡的 cargo 套件，安裝時建置 |
| 移除 | 停用：畫面與背景工作停掉，程式還在執行檔 | 解除安裝：執行檔一起刪掉 |
| 能放哪裡 | 任何地方 | 狀態列一格、側欄卡片一段字、右側欄一個分頁 |
| 出錯 | 跟主程式一起掛 | 獨立行程，只影響自己 |

先前決定不做執行時載入；「從 GitHub 安裝新 extension」做不到重新建置本程式（裝好的 App 沒有原始碼，依賴檢查也不收 git 來源），
所以外部 extension 改成獨立行程，預設建置與執行都關在 macOS 沙箱（`sandbox-exec`，預設全部拒絕），只開安裝時同意的權限。

## 安全分級

| 分級 | `plugin.json` 的 `level` | 能做什麼 | 安裝時 |
|---|---|---|---|
| 內建 | （編在本程式裡） | 任何事 | — |
| 資料 | `data` | 只貢獻 `language`、`theme` 或 `locale` 其中一種：同名欄位指定的定義檔（大小有上限），沒有 `bin` 與 `permissions` | 複製檔案 |
| 沙箱 | `sandbox`（預設；舊的安裝紀錄也是） | 狀態列、卡片、分頁，限同意的權限 | 下載預建執行檔，沒有就在沙箱裡建置 |
| 完全信任 | `full` | 同上，執行時不受沙箱限制、環境照使用者的 | 同上；要另外信任（`--trust`／勾選），帶 `CLAUDECODE` 時拒絕 |

完全信任不會比較快：每次請求一樣開一個行程。

## 相依與模組管理

`plugin.json` 的 `requires: [{name, version}]`，`version` 是 cargo 的寫法（不給是任何版本）；`name` 是內建的 id 或同一個市集裡的 extension。

- 程式碼的共用交給 cargo：extension 之間共用的部分做成 library crate，用 path 相依。市集的一個 commit 就把版本全部釘住，不需要另一套版本求解。
- 執行時的相依 cargo 管不到（啟用、停用、同意權限），所以由本程式做：相依鏈裡的資料型一起安裝，會執行程式的要使用者自己裝；
  停用被依賴的，依賴它的一起失效（啟用回來就恢復）；還有人依賴的不能解除安裝。
- 內建 extension 之間的相依寫在功能目錄（目前沒有），測試檢查存在且不繞圈；市集的語言 extension 依賴內建的 `highlight`。

## 市集與協定

安裝的建置在沙箱裡：整個市集 repo 唯讀（cargo 會往上找工作區的 `Cargo.toml`、`Cargo.lock`），只有建置用的幾個資料夾能寫，也不連網（依賴先在沙箱外抓好）。

### 版本 2

- 市集是一個 git repo，清單在 `.agent-management/marketplace.json`：`{name, plugins: [{name, source, description}], related: [repo 名稱]}`。
  `related`（可不寫）是放在它旁邊的其他 repo（同一個擁有者或同一個資料夾，最多 16 個），各自也是一個市集：跟著主市集一起加入、更新、搬家與移除，
  extension 從主市集搬到旁邊的 repo 時，裝好的會改記新的位置
  （格式照 Claude Code 的 marketplace，`source` 只支援 repo 裡的相對路徑），用 `名稱@市集` 指定。
- 每個 extension 資料夾有 `plugin.json`：`protocol`、`name`、`bin`、`title`、`description`、`version`、`tags`、
  `contributes`（`statusbar`、`card`、`tab`、`filter`、`language`、`theme`、`locale`）、`interval`（秒，最少 5）、`permissions`、`replaces`、`level`、`requires`、`icon`、`locales`、`restart`（選填，後兩個見「語系」與「要重新啟動的 extension」）。
  `icon` 是分頁與 extension 清單上的圖示，填主程式認得的名稱（`ui/controls/popup/entry.slint` 的 `Icons`，跟列與按鈕的圖示同一份）；不寫就用那一類的（主題、語系…），再不然是拼圖。
  `tags` 由做 extension 的人定，使用者只能拿來篩選，不能改。
- `filter`：側欄篩選按鈕的一個選項（標題用 extension 的 `title`）。選了才問：請求的 `targets` 是側欄全部的 repo 與 worktree，
  回答的 `matches` 是符合的路徑；結果留著，按 `interval` 重問。`plugin:<名稱>` 是命令列 `tree --only` 的代號。
- 權限：`read:workspace`、`write:workspace`、`network`、`signal`、`read:storage`（問系統磁碟可用空間，含可以清掉的）、`exec:git|date|caffeinate|pgrep|kill`、`open:url`、`clipboard`（後兩個要協定 5，見下）；規則在 `crates/features/market/src/sandbox.rs`。
  有任何 `exec:` 就停得掉同一個行程開出來的程式，停別的才要 `signal`。
- 安裝：裝在 data 底下；釘住預覽時的 commit。git 只走 https、ssh、本機路徑。
- 預建執行檔：`plugin.json` 的 `artifacts: {"version": "0.2.0", "targets": {"aarch64-apple-darwin": {"url", "sha256", "size"}, …}}`（架構另有 `x86_64-apple-darwin`；
  網址限 https，64 MiB 以內）。有這台電腦的架構、而且 `version` 跟 extension 的版本相同，就用 `curl` 下載、核對大小與雜湊後安裝，不需要 Rust；
  下載或核對失敗就停，原本裝的照舊，不改用建置。其他情況用 `cargo install --locked --path` 從原始碼建置。
  雜湊跟著使用者確認的 commit，只保證拿到清單上的檔案，不保證它是從那份原始碼建的。讀不懂 `artifacts` 的舊版 App 照舊建置。
- 每次請求開一次行程：stdin 一個 JSON（`protocol`、`method`、`data`、`locale`，有翻譯時 `messages`，視情況 `action`、`targets`），stdout 一個 JSON
  （`text`、`lines`、`actions`、`message`、`chips`；分頁是 `placeholder`、`rows`、`filters`、`footer`、`open`、`outcome`）；10 秒沒結束就停掉，最多讀 64 KiB。
  選填的 `active`（狀態列那一格標成作用中）與 `actions[].checked`（目前選中的項目）不給就是假。
- 回答的型別在 `crates/plugin-api`，說明檔與請求的在 `crates/features/market/src/external.rs`。
- 常駐連線（協定 3，`plugin.json` 寫 `"protocol": 3`）：一個 extension 一個行程，一直開著。stdin 一行一個請求（欄位同上，多一個 `id`），
  stdout 一行一個回答（帶同一個 `id`）；extension 也可以隨時主動推一行 `{"update": "statusbar｜card｜tab｜filter", …回答的欄位}`，
  畫面照它更新（一定排在它之前的回答後面）。沙箱規則與權限跟協定 2 一樣，只是起行程時定一次，所以授權、commit 或匯入的資料夾變了就重開。
  - 結束：本程式先關 stdin，extension 該自己結束；300 ms 後還沒結束就強制結束。停用、解除安裝與關視窗都會收掉。
  - 壞了：行程結束、一行超過 8 MiB 或一個請求 10 秒沒回答，就收掉這個行程，隔 2、4、8…最多 30 秒再開。
  - 命令列（`extension status` 等）一次呼叫開一個行程、問完就收，跟協定 2 一樣。
- 請主程式代做（協定 5，`plugin.json` 寫 `"protocol": 5`；一樣一個請求一個行程，舊版 App 拒絕安裝）：
  - 回答多兩個欄位：`browse: {"address", "external"}` 打開網址（只收 http、https；`external` 用預設瀏覽器，否則用內建網頁），
    權限 `open:url`；`copy` 放到剪貼簿，權限 `clipboard`。只有使用者剛做的動作（點列、按按鈕、送出欄位、確認對話框）的回答才照做，
    定時重讀與常駐行程推來的忽略。
  - `choose.folders: "<要扣掉的路徑>"`：選項由主程式填成側欄的資料夾、repo 與 worktree，extension 只拿得到使用者選的那一個。
  - 請求多 `levels`（目前資料夾由外到內的每一層，最後一個是它自己；worktree 走主要 repo 的層級）與 `webview`（有沒有內建網頁）。
- 接進主程式其他地方（協定 6，協定 5 能做的它都能做）。本程式自己的命令與引用種類優先，蓋不掉：
  - `plugin.json` 的 `commands: ["名稱"]`：`agent-management 名稱 …` 開一次行程，`method` 是 `command`、`args` 是命令名稱與後面的參數、`directory` 是
    目前的資料夾；`--dir <資料夾>` 與 `--json` 由主程式拿掉（前者換掉 `directory`）。回答的 `lines`、`message` 印出來，`output` 是 `--json` 印的東西，
    `error` 非空就以失敗結束。`browse`、`copy` 照做（下命令就是要它做）。
  - `refers: ["種類"]`：`<種類>:<代號>` 的引用；`method` 是 `refer`、`item` 是代號，回答 `referenced: {"label", "icon", "facts": [["名稱","值"]], "commands": [["子命令", …]]}`。
    內容一律放進圍欄；`commands` 只留第一個字是自己子命令的。
  - `web_actions: [{"id", "title", "icon"}]`：網頁工具列上的按鈕；按了 `method` 是 `web`、`action` 是 `id`、`item` 是網址、`input` 是頁面標題、
    `directory` 是這一頁所在的資料夾。`title` 可以在語系檔的 `messages` 翻譯。
- 解除安裝只拿掉程式，extension 寫的資料（`data` 資料夾，可能含它存的帳號 token）留著，同一個市集裝回來接得上；
  別的市集的同名 extension 拿不到，裝好時舊資料改名收在旁邊。
  打開網址與複製目前只有分頁做得到（狀態列的動作不處理）。

關鍵：**extension 不碰 Slint，只交出資料；畫面由主程式畫。** 上面的 Slint 限制因此一起解掉，之後真的要做執行時載入，介面也跨得過去。
代價是 extension 只能用主程式提供的畫面元件，要新元件得改主程式。

### 擴充點

| 擴充點 | 現在寫死的例子 |
|---|---|
| 右側欄分頁 | 文件、搜尋、Git、待辦、快速指令、佇列、清理、核可 |
| 中間區畫面 | 檔案檢視、用量頁、網頁 |
| 狀態列項目 | 系統效能、不休眠、額度 |
| 動作（標題列、右鍵選單、命令列） | MR |
| 設定區塊 | `model::settings::SETTINGS` |
| 開啟方式（接手「開終端機」「開檔案」） | `terminal.app`、`open.text` |

「開啟方式」是終端機與編輯器最自然的接點：沒有 extension 時照現在開外部 App，有 extension 時設定裡多一個「內建」選項。

### 畫面元件（主程式提供）

- `List`／`Tree`：列、圖示、徽章、右鍵動作
- `KeyValue`：標籤與值
- `Lines`：每行是帶樣式的片段，加游標。終端機與編輯器都用它。**已實作**（`ui/controls/lines.slint`，資料與事件在 `crates/lines`，
  `mise run lines` 開示範）：只交看得到的那幾行，捲動歷史由交資料的一方管；半形一格、全形兩格；
  回報打出來的字、按鍵、點擊、捲動行數與畫面大小。選取與複製還沒做
- `Form`：輸入框與按鈕

extension 回傳這些，主程式回送鍵盤、滑鼠、輸入法、大小改變的事件。

### `Plugin` 介面

型別在 `crates/plugin-api`（不依賴 Slint）：

```rust
pub trait Plugin: Send {
    fn interval(&self) -> Duration;   // 隔多久問一次狀態列與卡片
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String>;   // statusbar、card、tab、action
}
```

`Response` 就是協定裡 stdout 的 JSON。主機端在 `src/gui/addons/`：排程、在背景執行緒呼叫、把回答畫出來。實作有兩種：

- 市集裝的：`host::External` 把一次呼叫變成一次沙箱裡的行程。
- 內建的：各個分頁，與 GitHub、GitLab（各一份 `tabs::forge::Host`，卡片加分頁），
  在本程式裡、狀態留在物件裡。MR 一次問只回傳查好的、沒查的丟到背景，有東西在等時 `interval()` 縮成 1 秒，所以結果是一個個出現。
  卡片上的小字（`chips`）帶語意色 `tone`：`success`、`accent`、`danger`、`warning`、`muted`，MR 的狀態是 `mr-open`、`mr-draft`、`mr-merged`、`mr-closed`。
  新增一個就在 `addons/host.rs` 的 `Builtins` 登記，名稱用 extension 目錄的 id。

同一個行程裡的 extension 沒有沙箱。命令列不經過這個介面，照舊呼叫套件裡的函式（`extension status｜action｜tab｜card`）。

## 主題

顏色一律從 `Theme`（`ui/theme.slint`）來，全部有語意名稱（`window`、`card`、`text`、`accent`、`success`、`syntax-keyword`、`git-added`…）。
名稱清單在 `crates/features/theme/src/names.rs` 的 `TOKENS`（101 個，照底色、線與陰影、文字、按鈕與控制項、重點色與選取、圖示、狀態、git 與 diff、語法上色分組），預設主題是同一個資料夾的 `default.toml`（每個名稱深色、淺色各一個）；
畫面的 `Colors` 與程式裡的 `fields!` 都要跟它一樣，不一樣或畫面上沒用到，測試會擋。

主題 extension 是 `data` 級：`contributes: ["theme"]`、`theme` 指向一份同格式的 TOML（`name`、`[dark]`、`[light]`），
只寫想換的名稱，沒寫的先從相近的名稱推，再沒有才用預設的；不認得的名稱、寫不對的顏色、超過 16 KiB 都擋下來。市集清單的 `category` 決定列在哪裡：`"language"` 在設定的語法上色頁、`"theme"` 在主題頁、`"locale"` 在語系頁，其他（含沒寫）在核心 extension 頁；市集自己的頁面也照這四類分組。
設定 `appearance.theme`（`default` 或主題 extension 的名稱）；換了開著的視窗馬上跟著換，語法上色與行內程式碼的顏色也是。

重點色分三級，各有自己的名稱：主要動作（`accent`、`on-accent`：主要按鈕、送出、勾選）、選取（`selection`、`selection-text`：選到的列、分頁、設定頁籤；
預設是中性的淡底，不用藍）、輔助（`accent-muted`、`link` 連結、`focus` 輸入框外框）。

細的名稱沒寫時從粗的推出來，不會混進預設主題的顏色：`titlebar` 用 `window`，`inspector`、`statusbar` 用 `sidebar`，`popup`、`message` 用 `card`，
`button` 用 `control`，`selection` 用 `accent-soft`，`link`、`focus`、`checkbox`、`progress` 用 `accent`，`state-*` 與 `mr-*` 用 `success`、`warning`、`danger` 等，
`syntax-macro`、`syntax-attribute` 用 `syntax-function`。全部規則在同一個檔案的 `DERIVED`。所以只寫十幾個顏色也是完整的主題，要更細再一個一個加。
不再使用的名稱（`RETIRED`）寫了照樣能裝，只是沒有作用。
`am_theme::contrast::problems` 算每組字與底色的對比（內文 4.5:1、次要文字、連結、圖示、語法與狀態顏色 3:1，標題列、側欄、右側欄、卡片等底色都算，程式碼也算 diff 的底色；預設主題的測試必須全過），寫主題時可以拿來對。

不能換的：`std-widgets` 的內部（捲軸）、`AboutSlint`（授權要求原樣顯示），以及疊在上色文字上面的 `Theme.hidden`（刻意看不見）。

## 語系

程式、`plugin.json` 與市集清單裡的字都是英文原文，翻譯把原文對到另一種語言；沒翻到或佔位（`{name}`）對不上的那一句顯示英文。

- **App 的語系**是 `data` 級 extension：`contributes: ["locale"]`、`locale` 指向一份 TOML：`code`（例 `zh-Hant`）、`name`（它自己語言的名稱）、
  `[messages]`（原文 = 翻譯）。同一句英文在不同地方翻法不同時，鍵寫成 `原文##情境`。設定 `appearance.language` 是它的 extension 名稱。
- **一個 extension 自己的翻譯**：`plugin.json` 的 `locales: {"zh-Hant": "locales/zh-Hant.toml"}`，檔案裡有 `title`、`description`、`tags` 與 `[messages]`，都可以不寫。
  安裝時只複製 App 現在用的語言，其他的由使用者下載；選了哪個記在 `plugins.locales`。市集清單的每一項也可以帶 `locales`（代號 → 說明的翻譯）。
- 會執行的 extension 從請求的 `locale`（代號，`en` 是原文）與 `messages` 拿到翻譯，自己換好再回答。

句子怎麼加、怎麼檢查漏翻見 [development.md](development.md#顯示文字)。

## 要重新啟動的 extension

`plugin.json` 寫 `"restart": true`（不寫是 `false`）：安裝、更新、停用或解除安裝之後，開著的視窗照舊用開啟時的樣子，
設定頁顯示要重新啟動的提示與按鈕，重開才換。給會影響整個視窗、中途換掉會讓畫面前後不一致的 extension 用；一般的不用寫。
只影響視窗，命令列每次都是新的行程，馬上照新的。

## 語法上色

引擎是 `am-highlight`（`synoptic`：只用 `regex`，比對時間跟長度成正比）。語言是一份 TOML：副檔名（也可以是檔名，例如 git hook）、markdown 標的名稱，
加上規則；沒寫規則的不上色（引擎內建的各語言規則沒有用，不編進執行檔）。
規則寫成 `[[rules]]`，照寫的順序登記（同一個位置開始的，寫在前面的先算）：`kind` 加 `pattern`，或 `start`、`end`（可跨行；`escapable` 讓 `\` 跳脫結尾，
`interp_start`、`interp_end` 標出裡面夾的程式碼）；`extensions` 讓一條規則只用在語言的某幾個副檔名。用 `[[rules]]` 的 `plugin.json` 寫 `"protocol": 4`
（只有 `data` 級能用），讀不懂的 App 拒絕安裝與更新，裝好的照舊。舊寫法 `[[keywords]]`、`[[blocks]]` 仍支援（先登記所有 `blocks`），不能跟 `[[rules]]` 混用。
裝的時候編譯檢查每一條規則；開視窗載入時只看格式，用到那個語言才編譯。App 不帶任何語言的定義：語言是 `agent-management-syntax` 市集裡的資料型 extension（`lang-*`，97 個，一種語言一個、副檔名不重疊，依賴 `highlight`），沒裝就不上色。
markdown 裡的 HTML 與開頭的 front matter（`---` 是 YAML，`+++` 是 TOML）用 `html`、`yaml`、`toml` 那幾個語言的定義上色：`am_markdown::embedded` 指出位置，`am_highlight::embed` 各自上色再拼回同一行；沒裝的照 markdown。
每種副檔名都真的會上色的測試在 `am-highlight`，設 `AM_LANGUAGE_PLUGINS` 指到那個市集的 `plugins/` 資料夾才會跑。

畫面上是上色的 `StyledText` 墊在字幾乎透明的輸入框下面，選取、拷貝與引用不受影響。量過的大小與速度（5000 行 Rust）：
`synoptic` 執行檔多約 1.3 MB、44 ms；`syntect`（純 Rust）多約 1.8 MB、374 ms，而且沒有 TOML。
（這是挑引擎時連內建規則一起量的。只用引擎、不帶內建規則後，arm64 的 release 執行檔從 54,581,008 降到 54,315,984 位元組，少約 0.27 MB。）

## 介面底層維持 Slint

試過的限制（`StyledText` 只有 markdown 的子集、輸入框單色、清單換內容會捲回開頭、選單快捷鍵會搶按鍵）都繞得過去，
「extension 交資料、主程式畫」在任何原生框架都一樣，只有改成網頁畫面才會變，那是整個重寫。2026-12-21 決定維持 Slint；
要讓外部 extension 自己畫畫面時再評估。編輯器一邊改一邊上色用同一個做法：每一行都一樣高，墊在底下的字對得齊；
折行的位置跟輸入框不同時（少見）改顯示輸入框自己的單色字。

## 終端機與編輯器

| | 依賴（授權都在 `deny.toml` 允許清單；間接依賴未檢查） | 難點 |
|---|---|---|
| 終端機（**已做**，見 [終端機](guide/open/terminal.md)） | xterm.js（MIT，放在網頁元件裡）、`portable-pty`（MIT） | 選 xterm.js 是因為選取、重畫、輸入法組字都是現成的，不必自己畫 |
| 編輯器（內建的「文字編輯」用 Slint 的輸入框，底下墊一行一行上色的字與行號） | 沒有新的依賴 | tab 只有一格寬、一個檔案 256 KB 以內；注音沒有實測 |

接手 session 也開得在裡面（設定 `terminal.open_in`，預設仍是外部的 App）：在 PTY 裡跑同一支 `agent-management attach <id>`，鎖與狀態推導跟外部的一樣。
差別是結束 App 會結束裡面的 claude，外部終端機不會。

## 分頁的列與動作

分頁回答的 `rows` 每列可以有：`checked`（有值就畫勾選框，點它送 `toggle`）、`icon`（`question`、`eye`、`spinner`，檔案與資料夾的見下面）、`spin`、
`tone`（語意色，`muted` 是灰掉的完成項）、`detail_tone`（只給 `detail` 的語意色，標題維持一般的顏色）、`menu`（右鍵選單；有 `section` 的項目是可勾的，`checked` 是目前選中）。
`refer`（選填，`<種類>:<代號>`，寫法見 [cli.md 的引用](cli.md#引用)）讓這一列可以拖進對話；市集的 extension 只能指到分頁那個資料夾裡面，認不得的忽略。
回答另有 `filters`（輸入框下面的篩選標籤，`section` 相同的一行、`checked` 是開著的；使用者按了送 `<id>`）
與 `footer`（文字按鈕，接在 `lines` 最後一行的右邊，放不下就到它下面；`checked` 的是主要按鈕）。`lines` 顯示在列的上面（常用來說明或「沒有東西」）；`show` 請主程式在中間欄看分頁那個 repo 的一個 commit（`commit`，有 `path` 是其中一個檔案的改動）。

主程式送給分頁 extension 的請求用 `action`、`item`、`input`：點一列是只有 `item`；勾選框是 `toggle`＋`item`；右鍵選單、篩選、文字按鈕是它們的 `id`
（右鍵選單帶 `item`）；輸入框按 Enter 是 `submit`＋`input`，送出後輸入框清空；請求另外帶 `session`（目前選到的 session，沒選是沒有）。不認得的 `action` 回 `message`：顯示在狀態列，留到下一句。另外給 `outcome` 說它是哪一種：`"done"` 是做成了，過幾秒自己收掉；`"warning"` 是失敗的原因，會換色。

**資料夾樹與檔案清單**跟內建分頁畫成同一個樣子，不需要相依任何 extension，給下面這些欄位就好：

| 列 | 欄位 |
|---|---|
| 資料夾 | `icon: "folder"`、`expanded`（展開了沒有）、`depth`、`text`（裡面只有一個資料夾的併成 `a/b/c` 一列，放不下時先省略前面） |
| 樹狀裡的檔案 | `icon: "file"`，或照副檔名挑圖示的 `file-rust`、`file-markdown` 這類；`depth` 比資料夾多一 |
| 平行列出的檔案 | `icon` 同上，`text` 是檔名，`folder` 是所在資料夾（接在檔名後面、次要色，放不下時先省略它） |

資料夾列底下的列依 `depth` 畫導引線，不用另外給。檔案與資料夾固定一行；改動的狀態字母放 `detail`，顏色用 `detail_tone`。
`strong` 加 `expanded`（不是資料夾）是區段標題，`detail`（數量）接在標題後面。

`card: true` 的列畫成一張卡片：`label` 左上角的分類、`detail` 右上角的小字、`text` 標題、`meta` 細節、`body` 內容（純文字，太長由 extension 截短，`more` 是「看全文」之類的連結，按了等於點這一列）、
`status` 狀態那一行（顏色照 `tone`，`spin` 有轉圈）、`buttons` 畫成文字按鈕（`checked` 的是主要按鈕）。只有上面那串列（`rows`）能放卡片。

列還可以有：`segments`（一列由幾段不同樣式的字組成：空的一般、`muted`、`match`、`removed`、`added`）、`meter`（0～100，畫在 `detail` 前面的小長條，用來比大小或進度）、`expanded`（最前面的展開箭頭，值是展開了沒有，資料夾與檔案的列不畫箭頭；
點這一列就是切換，由 extension 記）、`selected`（選取底色）、`strong`（粗體）、`buttons`（列尾的小圖示按鈕，按了送 `<id>`＋`item`；`icon` 是主程式認得的名稱：
`replace`、`list`、`tree`、`plus`、`refresh`、`close`、`copy`、`stop`、`undo`、`search`、`sparkles`、`case`、`regex`）。回答另有 `toggles`（輸入框上面的一排開關，有 `icon` 的畫成圖示按鈕，按了送 `<id>`）、
`corner`（標題列右邊的圖示按鈕，按了送 `<id>`）、`more`（不常用的動作，收在標題列的「⋯」裡，按了送 `<id>`，`disabled` 的不列）、
`fields`（主輸入框之外的欄位，見下面的「欄位」）、`commands`（欄位下面並排的按鈕，第一個是主要的）、`below`（按鈕下面的欄位，用法同 `fields`）、
`choose`（請主程式讓使用者從清單挑一個：`title`、`options`（`id`、`text`、`detail`、`depth`），挑了送它的 `action`＋`item`＋`input`＝挑的 `id`）、`confirm`（請主程式問使用者要不要做，同意送它的 `action`＋`item`；按下去不會拿掉或蓋掉東西時帶 `safe: true`，按鈕就不是紅的）、
`pending`（還沒做完，主程式稍後再問，搜尋邊找邊累積就這樣）與 `reload`（磁碟上的檔案被改了，中間欄重讀）。
搜尋分頁就是用這些做的（`gui/addons/tabs/search/mod.rs`），條件存在 `state/search.json`。

### 欄位

`fields` 與 `below` 的每一個說要填的是哪一種內容（`kind`），主程式決定畫成什麼，所以同一種內容在每個分頁長得一樣。
不論哪一種，值都是字串，改了送 `set:<id>`＋`input`，在文字框按 Enter 送 `submit:<id>`＋`input`，不清空。

| `kind` | 畫成 | 值 |
|---|---|---|
| （沒寫、不認得的） | 文字框；`multiline` 是多行，加 `tall` 高一點 | 打的字 |
| `search` | 文字框，有字時多一顆清除 | 打的字 |
| `number` | − 數字 ＋；範圍是 `min`、`max` | 整數 |
| `date` | 可以打字，也可以從月曆挑 | `YYYY-MM-DD`，空的是沒有 |
| `choice` | 下拉選單，選項是 `options`（`id`、`text`、`detail`） | 選到的 `id` |
| `choices` | 可以選好幾個的下拉選單 | 逗號隔開的 `id` |

`choice` 與 `choices` 還沒有 `options` 時（例如還在讀）是文字框，所以先送欄位、讀到了再補選項就好。

- `label` 是欄位上面的標題，`optional` 在旁邊寫「選填」，`placeholder` 舉例；沒有 `label` 時 `placeholder` 就是說明。
- `value` 只在第一次打開時放進去，之後以使用者打的為準；要換掉就加 `replace`。
- 單行的文字框可以帶 `inner`（框裡靠右的圖示開關）與 `buttons`（框後面的文字按鈕），按了送 `<id>`。
- `checked` 有值就畫成勾選框，`placeholder` 是旁邊的字，按了送 `<id>`；`note` 只是一段說明；`columns` 是並排的幾個小輸入框，打字送 `set:<那一個的 id>`。

舊版的 App 不認得 `kind`，一律畫成文字框，也不顯示 `label`；要讓舊版也看得懂，`placeholder` 就寫完整。

## 內建功能的套件

能脫離主程式的部分放在 `crates/features/<名稱>/`，共用的錯誤型別、XDG 位置與外部指令在 `crates/core/`；清單見 [development.md](development.md)。
功能套件彼此不依賴，只依賴 `core`（錯誤型別、路徑、外部指令）與 `plugin-api`。

留在主程式的：畫面、命令列、`actions/` 的串接，以及 session、worktree、資料夾樹這些核心資料。
拆套件只分開原始碼與依賴方向；停用內建功能時畫面與背景工作停掉，程式仍編進執行檔。

## 哪些能搬到市集

搬出去的條件是：只用狀態列、卡片、篩選或分頁就能表達，而且沙箱裡做得到。不為了搬而用 `full` 級。
搬過去的登記在 `model/plugins/catalog.rs` 的 `MOVED`（更新後說一次要重新安裝），市集裡用同一個名稱。
真的從市集安裝並執行它們的測試在 `actions/plugins/moved.rs`，設 `AM_PLUGINS` 指到 extension 的 repo（要 commit 過）才會跑：
有預建執行檔的走下載，另有一個拿掉 `artifacts` 的 extension 在沙箱裡從原始碼建置。都要網路。

| 內建的 | 為什麼留著 |
|---|---|
| 待辦、佇列、快速指令、等待核可、驗收、裝置 | agent 的技能與命令列靠它們，session 也會用到 |
| GitHub、GitLab、MR、issue、pipeline、里程碑、通知匣、MR review、AI review、逐行意見 | 沙箱看不到 `gh` 的登入（`.config/gh`），彼此與核可也共用同一份程式 |
| CLAUDE.md 與記憶、用量、Claude Code 管理、歷史對話、搜尋對話 | 沙箱看不到 `~/.claude` |
| 搜尋與取代、文件、Git、標籤、改動快照 | 要寫 `.git` 或沙箱保護的檔案，也跟中間欄的檔案與 diff 連動 |
| CSV、資料庫、Markdown、檔案檢視、文字編輯、網頁、終端機，與對話頁上的功能 | 有自己的畫面，協定還沒有中間欄 |
| 清理 | 沙箱只讀得到匯入的資料夾，看不到用戶資料夾；分析也常超過一次請求的 10 秒 |

## 還沒做的

1. 其他內建功能改走 `Plugin` 介面。目前的型別表達不了的：
   - 右側欄分頁：**全部走通用分頁了**（文件、搜尋、Git、待辦、快速指令、佇列、核可、改動；`gui/addons/tabs/`，動作呼叫 `actions::` 的同一組函式）。
     通用列因此有：勾選框、圖示、語意色、右鍵選單、展開箭頭、片段、選取、列尾按鈕、拖放，回答有篩選、開關、欄位（含多行）、主要按鈕、確認與輸入名稱的對話框、
     `show`（看 commit 或 diff）、`file`（在中間欄打開或編輯檔案，只有內建的能用）、`open`、`moved`（檔案改名或刪掉，中間欄跟過去）、`reload`、`pending`。
     每個分頁的內容是一格，使用者可以把好幾格疊在同一個分頁（Git 是五格：改動、跟父分支比、分支、收起來的改動、歷史），plugin 不必知道自己擺在哪裡。回答的欄位都是選填的：
     - `lower` 是格子裡的第二串列、`split` 是上面佔的百分比（20～80），拖完送 `split:<百分比>`。`lower` 只有一列（收合的標題）時只佔那一列的高度。
     - `summary` 是寫在標題右邊的一句話（收合也看得到），`summary_tone` 是它的語意色。不認得的 App 會忽略，不必為此改 `protocol`。

     取捨：選到的列只有一層底色（不再有父層疊上去的淡底）。
   - 用量、歷史對話、補完、引用、Markdown：掛在各自專屬的畫面上。
2. 內建功能的命令與設定由各自的套件提供（現在在 `cli/` 與 `model/settings.rs`）。

`Lines` 元件（`ui/controls/lines.slint`、`crates/lines`）是編輯器的地基：每秒約 2900 行、保留 5000 行時事件迴圈不卡，
強制重畫一格 9～20 ms（含讀回像素）；大量輸出與注音候選字實機確認過。注音下的 Control+字母、選取與複製還沒做。
