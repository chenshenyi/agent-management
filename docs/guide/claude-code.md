# Claude Code 本身

管理 Claude Code 的版本、登入、plugin、技能、MCP 伺服器，以及 agent 會讀到的 `CLAUDE.md` 與記憶。
這裡的 **plugin 是 Claude Code 的**，跟本程式自己的 [extension](extensions.md) 是兩回事。

「設定 → Claude Code」底下四頁都是打開或按「重新整理」時才問 Claude Code，不會自己定時查。移除「Claude Code 管理」extension 就整組不列。

## 版本與登入

- **版本**：「檢查更新」上網查最新版（照你在 Claude Code 選的發佈頻道），有新版時才出現「立即更新」；按了才更新。「⋯」裡的「更新內容」用瀏覽器開官方的變更紀錄。
- **登入**：用什麼登入、訂閱方案、還有幾天到期。快到期時出現「重新登入…」（平常在「⋯」裡），開終端機執行 `claude auth login`，之後在瀏覽器完成。帳號的信箱與組織不顯示也不記錄。
- **檢查安裝**（「⋯」裡）：執行 `claude doctor`，照原文顯示結果。

視窗開著時每六小時在背景看一次登入狀態（不呼叫模型）。沒登入、已到期，或三天內到期時列在[待處理](attention.md)，點了到這一頁；登入之後幾分鐘內自己消失。

## Claude Code plugin

列出裝好的與附在 Claude Code 裡的，可以停用、啟用，「⋯」裡有更新、解除安裝。**改的是 Claude Code 自己的設定**，在終端機開的 claude 也一起變。

「找可以安裝的 plugin」列出 Claude Code 認得的市集裡的（裝的人多的在前，一次最多 30 個，打字篩選）。安裝前顯示說明與來源，確認了才裝；
裝在每個資料夾都能用的範圍。plugin 可以帶會執行指令的 hook，只裝信得過的。市集另外要求執行命令才能裝的會被拒絕，請在終端機裝。
新增市集要在終端機用 `claude plugin marketplace add`。

## 技能

列出每個技能從哪裡來、每一輪佔多少 context、用過幾次。技能沒用到也佔 context，用不到的可以停用。某個 repo 自己的技能不列。

Claude Code 沒有停用單一技能的命令，所以**停用只影響本程式啟動的 agent**（下一次啟動生效），在終端機自己開的 claude 照舊。屬於某個 plugin 的技能跟著那個 plugin。

## MCP 伺服器

列出每個資料夾都能用的伺服器與連線狀態；打開這一頁會連到每一個伺服器。某個 repo 自己設定的不列。

- **新增**：網址（HTTP、SSE）或在這台電腦執行的指令，加上選填的標頭或環境變數。內容經標準輸入交給 Claude Code 存，本程式不顯示、不記錄。清單上的網址只顯示主機，因為路徑也可能帶金鑰。
- **登入**：需要登入的有「登入…」，開終端機執行 `claude mcp login`。
- **移除**：連同存著的金鑰從 Claude Code 移除。claude.ai 帳號的連接器與 plugin 帶來的伺服器不能在這裡移除。
- **停用**：跟技能一樣，只影響本程式啟動的 agent。Claude Code 會在那次執行印一句「被政策擋下」的提示，是正常的。

## CLAUDE.md 與記憶

右側欄的「記憶」分頁列出在選到的資料夾裡開的 agent 會讀到什麼：

| 分類 | 有什麼 |
|---|---|
| 每個資料夾都會讀 | `~/.claude/CLAUDE.md` 與 `~/.claude/rules/` |
| 上層資料夾的 | 每一層的 `CLAUDE.md`、`CLAUDE.local.md`、`.claude/rules/` |
| 這個資料夾 | 同上，自己的 |
| 裡面的資料夾 | 子資料夾的 `CLAUDE.md`，agent 在那裡做事時才讀 |
| Claude Code 記住的 | 它自己存下的記憶；worktree 跟主要 checkout 共用 |

檔案照來源與資料夾列成樹，標題與資料夾點了收合。點一個檔案就在中間欄打開，在那裡[編輯](review.md#編輯文字檔)。右鍵可以直接編輯、用編輯器開、在 Finder 顯示、移到垃圾桶（先問）。
用 `@` 引入的其他檔案不列。

資料夾沒有 `CLAUDE.md` 時有兩個按鈕：「請 agent 寫…」開一個 session 執行 Claude Code 的 `/init`，讀整個資料夾寫一份（用一次額度，寫檔照你設定的權限）；
「空白檔案」建一份空的，在中間欄自己寫。
