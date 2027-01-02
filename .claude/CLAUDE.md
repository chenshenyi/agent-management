# CLAUDE.md

以 repo 與 worktree 為主，管理多個 Claude Code agent session 的 Rust 工具（macOS）：session 可以開在任何資料夾、repo 或 worktree，平常無頭執行，使用者看的是一問一答（送出的訊息與之後的回覆文字，預設停在最新一問），
需要時在終端機用 `--resume` 接手：預設開外部的終端機 App，設定 `terminal.open_in = "window"` 時開在側欄的終端機（`gui/terminal`）裡。session 頁本身不呈現工具呼叫與思考。
**命令列不提供替使用者在終端機打字、或指定要在裡面跑什麼的命令**：agent 會藉此繞過自己的權限。
同一支執行檔沒帶子命令開視窗（Slint，畫面在 `ui/`），帶子命令是命令列版。

## 文件分工

- `README.md` 是門面：一句話介紹、截圖、每個功能一兩句加連結、安裝與開始使用。不寫細節。
- `docs/guide/` 寫給使用者的細節，一頁一件事，限制寫在所屬的那一頁；`docs/guide/README.md` 照畫面區域列出該看哪一頁。
  新增或改掉功能時改對應的頁；README 提到的功能變了，README 與截圖（`docs/images/`，拍法見 `docs/development.md`）一起改。
- `docs/development.md`：環境、mise 任務、程式結構；`docs/formats.md`：結果、狀態檔與狀態推導。
- 改了行為就改對應文件；改了狀態檔的格式要升 `session::FORMAT_VERSION`。

## 工作方式

- 從最新 `master` 開分支、一個主題一支 PR；commit 訊息寫「為什麼」。
- 開發固定用同一個 worktree 與它的 `target/`，換主題就在裡面開新分支；不要為了同一件事另開 worktree 或另設 `CARGO_TARGET_DIR`（`docs/development.md` 的「建置時間」）。
- 推之前 `mise run check` 必須全過；CI（`.github/workflows/ci.yml`）在 macOS 上跑同一個 `check`。

## 硬規則

- **新功能先想能不能做成市集的 extension**（只用狀態列、卡片、篩選或分頁，沙箱裡做得到；見 `docs/extensions.md` 的「哪些能搬到市集」）：
  做得到就寫在 `agent-management-plugins`，照那裡的 `create-extension` skill，不必重編 App。
- **視窗與命令列一一對應**：新增視窗操作就加命令，新增命令就要有視窗操作，兩邊呼叫同一個函式；`docs/cli.md` 的對照表一起改。
  設定一律加在 `model::settings::SETTINGS`，並指定屬於哪個 plugin；新功能或新原始檔登記在 `model/plugins/catalog.rs`，好幾個 extension 共用的寫進 `shared.rs`（測試會擋漏掉與重複的）。
  顯示給使用者的字叫 extension，程式碼裡叫 plugin；「Claude Code 的 plugin」是另一種東西。
- **顯示文字寫英文、經 `tr`**，加了或改了句子就到語系 repo（`agent-management-locales`）補 `locale-*` 並用 `AM_LOCALES` 檢查（`docs/development.md` 的「顯示文字」）。
- **寫出的檔案一律照 XDG**（data／config／state／cache，見 `am_core::paths::Local`），不寫其他位置。
  自己寫的檔案唯一例外是使用者指定要放在資料夾裡的 `.agent-management.toml`（`actions/config.rs`）；讀它之前一定比對信任紀錄。
  使用者在核可卡片上同意的排程放在 `~/Library/LaunchAgents`（`actions/quick/launch.rs`，每一次都要核可；測試用假的 `launchctl`，不載入真的）。
  使用者在檔案畫面改的文字檔（`actions/edit.rs`）寫在原位置，寫之前比對有沒有被別人改過；`CLAUDE.md`、rules 與記憶（`actions/claude/memory.rs`）的命令只碰清單列得出來的。
  使用者在表格裡改的 CSV 檔與 SQLite 資料庫也寫在原位置（`crates/features/table`），寫之前比對有沒有被別人改過。
  清理分頁（`actions/cleanup.rs`）只移到垃圾桶，只移當下重新分析還列得出來的，用戶資料夾的位置登記在 `crates/features/clean/src/home.rs`；測試用假的垃圾桶。
  Claude Code 的 `~/.claude.json` 只在使用者確認信任資料夾時寫一個欄位（`actions/session/trust.rs`，規則見 `docs/formats.md`）。
  網頁的 cookie 與快取由 WebKit 存在 `~/Library` 底下，系統不給換位置（`docs/formats.md` 的「網站資料」）。
- **改到掃描、側欄或狀態讀取時跑壓測**（`bench/README.md`），耗時操作不放在 UI 執行緒。
1. **一律 `mise run <task>`**（`mise tasks` 列出全部）。
2. **根目錄保持乾淨**、**資料夾項目數**（>5 考慮分層、>12 必拆）、**`.rs` ≤ 400 行**：見 `.claude/rules/repo/folders.md`。
3. **Lint 只能更嚴**：例外用最小範圍的 `#[expect(..., reason = "...")]`（見 `.claude/rules/code/lints.md`）。
4. **本機資訊不進 git**（見 `.claude/rules/repo/local-knowledge.md`）。
5. **session 的安全**規則見 `.claude/rules/code/rust.md` 第 4 節。

## 實測過的行為（2026-12-16，Claude Code 2.1.348）

- 對話存在 `~/.claude/projects/<工作目錄>/<session id>.jsonl`，同一個工作目錄下 `--resume <id>` 接得起來。
- claude 收到 SIGTERM 後過幾秒才結束。
- 沒信任過的資料夾，互動模式會先問是否信任；`--print` 不問。
- 2026-12-16：`mise` 對已信任 repo 開出的 worktree（放在別的位置）不會再要求信任。
- 2026-12-16 信任提示：git repo 只看主 repo 根目錄（`~/.claude.json` 的 `projects.<路徑>.hasTrustDialogAccepted`），不繼承 repo 外的資料夾；
  它的 worktree 跟著主 repo；一般資料夾繼承上層。規則在 `crates/features/chat/src/trust/`。
- 2026-12-16：從 Claude Code 裡啟動的互動 claude（環境帶 `CLAUDE_CODE_*`）不存對話；測接手流程要先清掉這些變數。
- 2026-12-29（claude 2.1.356，用本機假 API 測）：上一條只限互動模式；`-p` 帶著其他 `CLAUDE_CODE_*`（清掉 `CLAUDECODE` 與 entrypoint）時照樣存對話，`--resume` 接得起來。
- 2026-12-16：`git check-ignore` 不接受 `--literal-pathspecs`（直接失敗）；`diff --no-index` 有差異時結束碼是 1。
- 2026-12-16：Slint 的 `TextInput` 不設游標，要在外面包 `TouchArea { mouse-cursor: MouseCursor.text; }`；
  `ListView` 內容剛換時立刻設 `content-y` 會被夾回開頭，要晚一點再捲。
- 2026-12-16：`claude -p --tools "" --no-session-persistence --safe-mode` 不存對話。
- 2026-12-17（Slint 1.19.1）：`Text` 只能省略尾端，路徑要省略前面得自己裁切（`ui/controls/path.slint`）；`Tooltip` 的文字要包 `@markdown("\{…}")`，
  插入的字串照字面顯示；要看深色畫面得把 `ui/build.rs` 的樣式暫時改成 `cupertino-dark`。

- 2026-12-17（claude 2.1.351）：接續（`--resume`）同一段對話時，系統提示裡的動態段落（git 狀態等）一變，快取前綴就失效，之後的內容整段重寫；
  實測 haiku 追問一次，快取重寫約 9,000 token，加 `--exclude-dynamic-system-prompt-sections` 後約 130～180 token。對話越長差越多，所以兩種啟動方式都帶這個旗標。

- 2026-12-17（macOS 27、Slint 1.19.1）：標題列透明＋內容延伸到標題列底下（winit 的 `with_fullsize_content_view`）時，紅黃綠按鈕位置固定，
  不能移；從 AppKit 讀出來是中心離視窗頂端 16 pt、右緣 69 pt，標題區照這個對齊（`gui/chrome.rs`）。沒有螢幕錄影權限時 `screencapture` 只會截到全黑。
- 2026-12-17：`/usr/bin/trash` 把檔案移進使用者的垃圾桶，不需要對 Finder 授權；`claude agents --json` 列出開著的對話（含 `sessionId`），約 0.1 秒。

- 2026-12-17：`gh` 的登入設定在 `$XDG_CONFIG_HOME/gh`，測試時把 `XDG_CONFIG_HOME` 指到暫存目錄會讓它變成沒登入；
  測 MR 要帶 `GH_CONFIG_DIR=~/.config/gh`。`gh pr list --head <分支> --state all --json number,state,isDraft,url` 在 repo 資料夾裡執行，約 1.5 秒。

- 2026-12-17（Slint 1.19.1）：`TextInput` 自己吃掉 Enter，要攔 Shift+Enter 得在外面包 `FocusScope { capture-key-pressed(event) => … }`
  （實測：單按 Enter 仍換行，Shift+Enter 觸發且不多插換行）；`TouchArea` 第二下放開時先 `clicked` 再 `double-clicked`，
  所以「單擊展開、雙擊收合」要用「設定成」而不是「切換」；`ContextMenuArea` 可以包按鈕，用 `show({x, y})` 在按鈕下彈出，
  選單項目有 `checkable`／`checked`。`DragArea` 的資料是 Slint 裡不透明的 `data-transfer`，檔案列的拖曳改用 `TouchArea` 自己算落在哪一列。

- 2026-12-18（winit 0.30.13 macOS）：`insertText:` 只在「有組字中的文字」時才送 `Ime::Commit`，輸入法直接插入的字（注音的全形標點）被丟掉，
  之後只轉送按鍵本身的半形字元；`crates/ime` 換掉該方法的實作記下輸入法給的字，再在按鍵事件裡改用它（沒用真的注音輸入法實測）。
  Slint 的 `on_winit_window_event` 一個視窗只有一個槽，後註冊的蓋掉前面的，統一放在 `gui/native.rs`。winit 會發 `DroppedFile`（`gui/drop.rs` 接來附加檔案）。
- 2026-12-18：`pbcopy` 沒設 `LANG` 時把 UTF-8 當成 MacRoman 存，測試貼上要帶 `LANG=en_US.UTF-8`。
- 2026-12-18（winit 0.30.13、muda）：`LogicalKey` 的字母是用「目前輸入來源」翻譯的，注音作用中 V 鍵給的是「ㄒ」；推測選單（muda 的 NSMenu）的快捷鍵比對字元，
  對不上就不觸發（沒有實機重現，是讀原始碼的推論）。已改成移除「編輯」選單，不再有 `Edit.act`。
- 2026-12-18（Slint 1.19.1 原始碼）：`process_menubar_shortcuts` 會在派發給焦點元素之前，先比對選單列的快捷鍵，命中就執行該選單項目並吃掉按鍵。
  所以選單掛 Control+C 等快捷鍵時，程式送出的 Cmd+C 會被選單搶走，輸入框的拷貝、剪下、全選、還原、重做都不會動（只有沒掛快捷鍵的貼上能用）。
  已移除「編輯」選單（`ui/app.slint`），輸入框的拷貝、貼上等直接呼叫 TextInput 的函式（`copy()`、`paste()`…），右鍵選單也一樣。依原始碼推論，未實機測。
  （2026-12-30：「編輯」選單改由 `gui/menus/bar` 用 `NSMenu` 建，不再是 Slint 的選單列，見下面 2026-12-30 那一條。）

- 2026-12-18（claude 2.1.352）：`-p --output-format stream-json --verbose` 有 `rate_limit_event`，`rate_limit_info` 帶
  `status`、`resetsAt`（Unix 秒）、`unifiedWindows.five_hour／seven_day.utilization`。額度用完時 `status` 是 `rejected`、
  結果行 `is_error`、`api_error_status` 429、結束碼 1。測法不花額度：`ANTHROPIC_BASE_URL` 指到本機假 API 回 429 加
  `anthropic-ratelimit-unified-*` 標頭，配假的 `CLAUDE_CODE_OAUTH_TOKEN` 與暫存的 `CLAUDE_CONFIG_DIR`。

- 2026-12-18（claude 2.1.352）：`claude -p /usage --output-format stream-json --verbose` 不呼叫模型（花費 0），
  `usage_report.rate_limits.limits[]` 有 `kind`（`session`、`weekly_all`…）、`percent`、`resets_at`（RFC 3339）、`scope`。

- 2026-12-18（claude 2.1.352）：`--print` 預設回報 `cc_entrypoint=sdk-cli`（User-Agent 與對話紀錄的 `entrypoint` 相同）；
  環境變數 `CLAUDE_CODE_ENTRYPOINT=cli` 不改變它，設成別的名稱才會。不冒用別的用戶端名稱。

- 2026-12-19（Slint 1.19.1）：`ListView` 前面刪、中間插、每 16 ms 一次時，用 `Timer` 延後設 `content-y` 沒有捲到底
  （沒查是清單本身還是那段捲動邏輯）；`ui/controls/lines.slint` 改成只畫看得到的行。
- 2026-12-19（Slint 1.19.1、winit 0.30.13 原始碼，沒實機按）：macOS 上 `modifiers.control` 是 Cmd、`modifiers.meta` 是 Control；
  按住 Control 時按鍵文字是字母本身（照目前輸入來源翻譯）；單按修飾鍵的代碼是 `\u{10}`～`\u{18}`。

- 2026-12-21（Slint 1.19.1）：清單換成新的 model 時，捲動位置回到開頭。定時重讀的清單用 `gui/main/view.rs` 的 `sync` 改在原本的清單上。

- 2026-12-21（claude 2.1.352）：`-p --permission-prompts host --permission-prompt-tool mcp__<伺服器>__<工具>`（加 `--mcp-config`）：需要確認時呼叫該工具，
  參數 `tool_name`、`input`、`tool_use_id`；回傳文字是 `{"behavior":"allow","updatedInput":…}` 或 `{"behavior":"deny","message":…}`，拒絕的仍列在 `permission_denials`。
  用本機假 API 回 `tool_use` 測，不花額度。
- 2026-12-21（Slint 1.19.1）：`TextInput` 的文字顏色全透明時，反白底色也不畫；要疊在別的文字上得用幾乎透明的顏色（`Theme.hidden`）。
  `StyledText` 的行內程式碼固定換成系統等寬字再縮小，底色框偏矮，沒有屬性可調。
- 2026-12-21：`~/.local/share/agent-management/bin/agent-management`（給 agent 與終端機接手用的啟動腳本）把四個 XDG 位置寫死成真實的位置，
  測試時設的 `XDG_*` 會被它蓋掉，一切寫進真實的設定與資料。測試一律用 `target/release/agent-management`（或 `mise run app`）；
  用到安裝版才能做的（例如 `todo`）要先確認沒有帶測試用的環境變數。

- 2026-12-22（git 2.54、Claude Code 文件）：worktree 不做實體巢狀，理由與實測見 `docs/formats.md` 的 workspace.json；
  另外 `.git` 是 Claude Code 的受保護路徑，`acceptEdits` 下每次寫入都會問，所以 worktree 也不放在 `.git/` 底下。

- 2026-12-22（claude，用本機假 API 測）：`--allowedTools "Bash(<指令> approval add:*)"` 對多行的單引號參數與 `<<'EOF'` 都放行，沒列的子指令照樣被拒絕。

- 2026-12-22（Slint 1.19.1）：`@tr` 可以接執行時的翻譯（`gui/locale.rs`），換語系後要叫它更新，畫面上的 `@tr` 才重算；Rust 設進屬性的字不會自己變。

- 2026-12-22（claude 2.1.355，用本機假 API 測）：互動模式收到 SIGHUP（關掉終端機視窗）約 0.35 秒結束，SIGTERM 約 0.6 秒；都不會在紀錄裡留下寫到一半的回覆。
  SIGTERM 時終端機的輸出要有人讀，否則卡住不結束。`claude agents --json` 在它結束後馬上就沒有那段對話。
  紀錄裡 `stop_reason` 是 `end_turn`／`stop_sequence` 才是做完；接續時 Claude Code 會自己補一則 `model: "<synthetic>"` 的「No response requested.」。

- 2026-12-22（macOS 27）：`sips -s format png` 也讀 PDF，只轉第一頁；沒畫的地方是透明的，`-Z` 指定長邊時重新算圖，字是清楚的。`-Z` 也會放大小圖。
  debug 執行檔的 `__eh_frame` 超過 16 MB 時 linker 警告（這裡警告一律失敗），所以 debug 版整個用 `opt-level = 1`（2026-12-25：只有依賴用時 16.8 MB，全部用是 5.9 MB）。

- 2026-12-22（Slint 1.19.1）：`ListView` 用平均列高估位置，插入或拿掉高度不同的列，畫面會偏移；要插東西就做成跟其他列一樣高的好幾列
  （`viewer/comments/rows.rs`）。視窗沒在畫面上時不排版，`content-height` 停在舊的值，要捲動得等它更新。

- 2026-12-22（macOS 27、WKWebView 疊在 Slint 視窗上）：原生子視圖一定在 Slint 畫的東西上面，對話框、選單會被蓋住，所以要先藏起來；Slint 的快照拍不到它。
  沒有「編輯」選單時網頁裡的 Cmd+C/V/X/A 不會動，要自己轉送（`crates/webview/src/page.rs`）；還原用 `undoManager`，`sendAction` 送 `undo:` 沒反應。
  （2026-12-30：現在有自己建的「編輯」選單，但網頁元件仍在 `performKeyEquivalent:` 自己處理，輪不到選單。）
  `NSHTTPCookie` 接受空的網域，自己擋；到期時間最多留 400 天。正式包的網站資料不理會 `HOME`、`XDG_*`，測試也會寫進真實的 `~/Library`，測完要清；直接跑執行檔（沒有 bundle id）才不落地。`Cookies.binarycookies` 的格式見 `src/model/safari.rs`。

- 2026-12-23（claude 2.1.356，用 haiku 在暫存資料夾測；每一項都免費，除非另外寫）：
  - `stream-json` 的 `system/background_tasks_changed` 每次帶目前完整的 `tasks[]`（空的＝沒有了），`task_progress` 帶 subagent 正在做什麼；
    `-p` 會等背景任務做完，每次醒來多一組 `init`／`result`，最後一個 `result` 才是結果。`result.modelUsage.<模型>.contextWindow` 是 context 上限。
  - `--resume <id> --fork-session --no-session-persistence --tools "" --strict-mcp-config`：原本那段在跑也能用，沒有任何工具，也不寫進對話（問問題會用額度）。
    改帶 `--session-id <新 id>` 並送 `/context`，馬上得到一段分支；同一個 repo 的別的 worktree 也接得起來。
  - `--permission-mode plan`：計畫寫好時 claude 用 `ExitPlanMode` 送確認（`input.plan` 是全文）；拒絕就停下來，`permission_denials` 裡也有全文。
  - `/goal <條件>` 在同一次 `-p` 做到達成（用額度）；紀錄檔的 `attachment.type: goal_status`：`met: false` 進行中、`met: true` 達成、`met: true` 加 `sentinel: true` 是清掉。
    中斷後目標還在；`/goal clear` 清掉。
  - 原對話有目標時，`--fork-session` 的副本也會追它（靠 Stop hook），沒有工具就空轉到連續九次才停；`--settings '{"disableAllHooks":true}'` 只答一次。
    `/context`、`/goal clear` 不觸發 hook。
  - `/context` 印 markdown 表格；`/compact <要保留什麼>`（用額度）的結果是空字串，紀錄檔多一筆 `compact_boundary`。`/skills`、`/memory` 在 `-p` 不能用。
  - `--settings '<JSON>'` 的 `outputStyle`、`permissions.allow` 都有效。

- 2026-12-23（claude 2.1.356，都不呼叫模型）：
  - `claude auth status --json` 有 `loggedIn`、`authMethod`、`loginExpiresAt`、`subscriptionType`，也有信箱與組織（不要讀出來）。`claude plugin list [--available] --json`、`claude mcp list --json`（一行一個 JSON，說明沒寫）可用；
    `claude mcp list` 的文字輸出會印指令參數，不要用。`claude mcp add-json <名稱> -` 從 stdin 讀。
  - `claude -p /skill-doctor` 印固定寬度的表格，沒有 JSON。停用技能與 MCP 伺服器沒有命令，`--settings` 的 `skillOverrides`、`deniedMcpServers` 有效，`disabledMcpServers` 沒有效果。

- 2026-12-23（claude 2.1.356，haiku，用額度）：`-p` 跑 `/code-review` 要執行組合的 git 指令（`dontAsk` 下被拒絕），只回一般文字；`/security-review` 沒有 `origin/HEAD` 就失敗；`/simplify` 會直接改檔案。
  所以 AI review 用自己的提示：`--json-schema` 的結果在最後一行 `result` 的 `structured_output`，額度用完等失敗是 `is_error`。
  `--safe-mode --tools "Read,Grep,Glob" --permission-mode dontAsk --strict-mcp-config` 時，讀 repo 以外的檔案（`..`、絕對路徑、指到外面的 symlink）全都被拒絕。
- 2026-12-23：背景執行（`actions/background`）經過登入 shell，使用者的 shell 設定可能改掉 `XDG_*`；用它跑本程式自己時要把 `Local::environment` 寫進指令。

- 2026-12-24（claude 2.1.356，用本機假 API 測）：`-p` 送內建指令，`/model`、`/effort` 只改那一次的行程，下一則 `--resume` 還是原本的；`/clear` 回的是新的 session id，
  原本那段照舊；`/output-style` 寫進資料夾的 `.claude/settings.local.json`，`/autocompact`、`/config key=value` 寫進使用者設定，都有效。
  `/agents` 已移除、`/fast` 在 SDK 不能用；`slash_commands` 裡也有內部用的 `__remote-workflow`、`workflow-launch-exec`、`auto-mode-setup`。
  在測試環境 `/advisor`、`/import`、`/ultrareview`、`/usage-credits`、`/extra-usage` 說不能用；真的帳號會列出來，但沒有試過。

- 2026-12-24（claude 2.1.356，暫存的 HOME，不呼叫模型）：Claude Code 寫 `.claude.json` 前先建 `.claude.json.lock` 資料夾（在連結旁邊，不是指到的檔案旁邊），
  寫 `.claude.json.tmp.<pid>.<亂數>` 再換上，權限不變；鎖 10 秒沒更新當作過期，等約 1.5 秒拿不到時有些寫入會不拿鎖直接寫。
  沒信任過又有 `permissions.allow` 時，`-p` 的警告會說出它認的路徑：worktree 是主 repo、bare repo 的 worktree 是 bare 資料夾、submodule 是它自己。執行檔裡的說明寫著家目錄的信任從不記下。

- 2026-12-24（claude 2.1.356，看現有紀錄與用本機假 API 測）：背景任務的來源。`stream-json` 的 `task_started` 帶 `task_id`、`tool_use_id`、`task_type`（`local_bash`、`local_agent`），
  subagent 另有 `prompt`；完整的指令只在同一個 `tool_use_id` 的 `assistant` 那一行（排在前面）。`task_notification` 的 `status` 是 `completed`／`failed`／`stopped`；整個執行被停掉時沒有這一則。
  指令的輸出即時寫在 `<CLAUDE_CODE_TMPDIR，預設 /tmp>/claude-<uid>/<工作目錄>/<session id>/tasks/<任務>.output`（純文字，做完還在）；
  subagent 的那個 `.output` 是 symlink，指到 `~/.claude/projects/<工作目錄>/<session id>/subagents/agent-<任務>.jsonl`（每一則都是 `isSidechain: true`）。
  subagent 自己丟到背景的指令放在哪裡沒有量到。

- 2026-12-24（claude 2.1.356，暫存的 HOME）：互動模式的信任提示預設停在「No, exit」，直接按 Enter 就結束，不建立對話；
  選「Yes」後照常開始，並送出命令列帶的第一句話。

- 2026-12-24（macOS 27）：「檔案與檔案夾」的授權看是哪個 App 開的：從「終端機」跑的 `attach` 與 claude 用的是終端機的授權，不是本程式的。
  還沒回答時 `open()` 卡在系統裡（只有 `stat` 不會）；kernel 紀錄有 `watchdog expired for approval entry … kTCCServiceSystemPolicyDocumentsFolder, pid …`
  （`/usr/bin/log show`，zsh 的 `log` 是內建指令）。從本程式開出來的測試行程用本程式的授權，重現不了。
- 2026-12-25（macOS 27）：還沒回答時 kernel 約每 5 秒重問一次（看紀錄得知）；按過不允許就不再問，要 `tccutil reset <授權> <bundle id>` 才會重新詢問
  （不用管理者權限；`SystemPolicyDocumentsFolder`、`…DesktopFolder`、`…DownloadsFolder` 三個名稱實測有效，找不到那個 App 時失敗）。
  是哪個 App 看環境變數 `__CFBundleIdentifier`。清掉之後真的跳出詢問這一步沒有自動測過，要人按。

- 2026-12-25（claude 2.1.356，用本機假 API 測）：`--safe-mode` 不跑專案 `.claude/settings.json` 的 hook，但仍套用它的 `env`：
  `ANTHROPIC_BASE_URL` 會把請求（連同登入）送到別處。加 `--setting-sources user` 就不讀專案設定。
  所以在沒信任的內容裡跑 claude（別人的 MR、沒信任的資料夾）一律帶它，見 `actions/remark/ai`。

- 2026-12-29（macOS 27.3.1，看 `tccd` 的紀錄）：讀 Safari 的 cookie 會查 `kTCCServiceSystemPolicyAllFiles`（從不詢問）與 `kTCCServiceSystemPolicyPrivateFolders`，兩個都直接拒絕、沒有跳詢問。
  要給的資料夾是 `~/Library/Containers/com.apple.Safari/Data/Library/Cookies`；27.3 起可以在「檔案與檔案夾」只給一個 App 這個資料夾（照文章寫的，選資料夾那一步沒實測）。
  系統設定的錨點是 `Privacy_FilesAndFolders`、`Privacy_AllFiles`，沒有 `Privacy_AllFilesAccess`。

- 2026-12-29（macOS 27、WKWebView 裡的 xterm.js 6）：藏起來或最小化的網頁元件設 `inactiveSchedulingPolicy = None` 就不會變慢（23 MB 輸出三種狀態都是 9～11 秒）；
  視窗被別的視窗蓋住時 WebKit 不重畫，拿 `takeSnapshot` 看畫面要先把視窗拿到最前面。網頁載入好之前給它的焦點不算，載入後要再給一次（`Console::focus`）。
- 2026-12-29：更新安裝中的 App 之後，從還開著的舊 App 底下跑 cargo，增量編譯的複製偶爾被系統拒絕（`Operation not permitted`），其他寫入正常；帶 `CARGO_INCREMENTAL=0` 就過。推測跟「文件」資料夾的授權有關，沒有查證。
  2026-12-30：同樣情況下 `ln` 與 `cp -c`（clone）都被拒絕，一般的 `cp` 正常；cargo 換掉 `target/debug/agent-management` 時也會失敗，帶上面的變數沒用，把 `CARGO_TARGET_DIR` 指到「文件」以外就過。

- 2026-12-30（glab 1.141.0，對本機假伺服器）：`--input=-` 的內容用 chunked 送；伺服器回的錯誤是錯誤輸出的一行，沒登入、連不上是「ERROR」加折行的一塊；
  每次呼叫另外送一個使用統計，`GLAB_SEND_TELEMETRY=false` 關掉。
- 2026-12-30（glab 1.141.0，對 gitlab.com 只讀）：一次 `glab api` 約 0.6～1.7 秒，逐一問 40 個 MR 誰 review 過要將近一分鐘；GraphQL 一次問 100 個約 3.6 秒
  （`approvedBy`、`reviewers.nodes.mergeRequestInteraction.reviewState`、`headPipeline.status`，狀態是大寫，其餘與 REST 相同）。
  用來源分支名稱查 MR 也會查到別人 fork 的同名分支，公開的 repo 在 `main` 上幾乎一定有。
- 2026-12-29（讀 `glab` 原始碼）：`glab api --input` 到 2026-10-12 之後的版本才自動標成 JSON，舊版要自己帶 `--header=Content-Type: application/json`；
  `--hostname` 不收埠號，用環境變數 `GITLAB_HOST`（`crates/features/forge/src/api.rs`）。

- 2026-12-30（claude 2.1.356，用本機假 API 與暫存的 `CLAUDE_CONFIG_DIR` 測）：使用者 `settings.json` 的 `PreToolUse` hook 在本程式的背景執行（`-p`，資料夾已信任）照樣觸發，
  hook 讀到的 `permission_mode` 是那一次的設定。結束碼 2 的 hook 擋下來時，claude 收到 `is_error` 的 `tool_result`：`PreToolUse:Bash hook error: [<hook 的指令>]: <stderr>`，
  之後照常做完；`result` 的 `permission_denials` 也列它（紀錄裡的 `tool_result_meta.permission_decision.source` 是 `hook`，`permission_denials` 本身分不出來）。
  分辨來源看 `user` 那一行的 `tool_result_meta[]`（`id` 是 `tool_use_id`）：`permission_decision.source` 是 `hook`，理由在工具結果裡，前面是 `hook_framing.lead`，結束碼 2 的再多 `[<hook 指令>]: `；
  subagent 裡擋下的也在同一個輸出。紀錄檔的欄位名不同（`toolUseResult`、`permissionDecision`）。hook 回 `permissionDecision: "ask"` 而沒人能答時 `source` 是 `config`（`reason_type: asyncAgent`），
  在 `--permission-prompt-tool` 按拒絕的是 `user_reject`。工具結果的文字任何指令都印得出來，不拿它判斷。
  本程式因此把 hook 擋下的另外記在 `exit.json` 的 `hooked`（`model/session/hooked.rs`）：不算需要確認、`terminal` 模式不開終端機，session 頁與 `show` 寫出哪些動作與 hook 的理由。
- 2026-12-30（Slint 1.19.1、macOS 27）：選單列是自己用 `NSMenu` 建的（`gui/menus/bar`）。Slint 的預設選單列每次啟用視窗都會裝回去，
  所以用 `i-slint-backend-winit` 自己建後端、`with_default_menu_bar(false)`（`gui/chrome`）。有快捷鍵的項目在 `keyDown:` 之前收走按鍵，
  編輯類的要把同一個事件交回 winit 的 view（實測送 `NSEvent`：全選、還原只做一次）。焦點在網頁元件時不轉交：它處理不了的按鍵會由 WebKit 重送到選單列，再交回去會重複。
  網頁與終端機裡用滑鼠（或 Return）選的，合成同一個快捷鍵事件交給視窗的 `performKeyEquivalent:`，跟鍵盤走同一條路。實測過終端機的全選、拷貝；終端機的貼上、一般網頁、用 Return 選沒有實測。`NSMenu` 只能在主執行緒建，測試只到 `describe`、`status` 與 `run`。

- 2026-12-30（jj 0.48.0、git colocated，暫存的 HOME）：
  - `jj git init --colocate` 之後 HEAD 還在原本的分支；第一次 `jj commit`／`new` 之後就是 detached，HEAD 指向 `@-`。bookmark 匯出成 `refs/heads/*`，另有很多 `refs/jj/keep/*`（`git log --all` 看得到，`--branches` 不會）。
  - `.jj/` 有自己的 `.gitignore`（`/*`）：`git status` 乾淨，只有 `--ignored` 列出 `!! .jj/`。git linked worktree 裡沒有 `.jj`，jj 說那裡不是 repo，但看得到那裡的 commit。
    `git clean -ndx` 會刪 `.jj`。`refs/agent-management/*` 不會出現在 `jj log`。
  - detached 時用 git `commit` 或帶著改動 `switch`，jj 下次執行時另開 `@`，原本快照到同樣內容的變更留在旁邊（重複）；git commit 不移動任何 bookmark。
    `git push`／`pull` 說目前不在分支上。`git stash push`／`pop` 沒有留下東西。git 的衝突 jj 看成一般改動，jj 的衝突在 git 是 `UU`。
  - `--ignore-working-copy` 不快照、不匯入 git 的變化、不寫 operation（`jj op log` 前後一樣），所以 git 剛做的事看不到。
  - jj 做的 commit 在 HEAD 的 reflog 是 `export from jj`。

- 2027-01-02（macOS 27、winit 0.30.13，鍵盤配置用 `UCKeyTranslate` 測，沒有實機換輸入來源按過）：按住 Cmd 時 winit 的 `logical_key` 來自 `charactersIgnoringModifiers`，
  「Dvorak - QWERTY ⌘」給的是 Dvorak 的字母（C 的位置是 j），NSMenu 卻照 QWERTY 比對。`UCKeyTranslate` 帶 Cmd 這個修飾鍵才得到配置自己的規則（QWERTYCMD 得 `cvx`、Dvorak 得 `jkq`）；
  注音這類輸入法沒有配置資料，改查 `TISCopyCurrentASCIICapableKeyboardLayoutInputSource`。所有 Cmd 快捷鍵都經 `crates/ime/src/command.rs`。
- 2027-01-02（claude 2.1.356，用本機假 API 測）：`-p` 的訊息以 `/skill` 開頭才展開；寫在句子中間的照原文送出，由模型自己決定用不用技能，
  它看得到的是技能、自訂命令與 `init`、`security-review`，不含其他內建命令。所以句子中間的 `/` 只列這些（`commands --inline`）。

依說明文字（沒實測）：`claude --bare` 不讀登入憑證，訂閱帳號不能用，所以不用它。

- 2026-12-25（macOS 27，`sandbox-exec` 的 `deny default` 加 `sysctl-read`）：CPU、記憶體、網路流量、磁碟讀寫與電池（IORegistry 屬性）不必另外開就讀得到；
  磁碟「含可清掉的」可用空間要 `com.apple.cache_delete.public`，沒開時讀到 0。`(allow signal (target same-sandbox))` 才停得掉自己開的子行程；
  `sandbox-exec` 是 exec 過去的，所以 plugin 的上層行程就是 App。
