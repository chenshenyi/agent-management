# 計畫：MR review、iOS 模擬器、Android 模擬器

2026-12-23 寫的計畫。2026-12-30 對照程式碼：階段 1～3 已經做好（MR review 含 GitLab），階段 4（即時畫面）還沒動工。
下面是當時的設計，實際行為看 [使用說明](../guide/README.md)；各階段在核可分頁各有一張卡片，核可後才開始。

「事實」分兩種：Orca 的部分讀自它的原始碼（[stablyai/orca](https://github.com/stablyai/orca) `b5a001b`，MIT），沒有執行過；
模擬器的指令在寫計畫的機器上都沒跑過（沒有完整的 Xcode、Android SDK 與 Node）。

## 一個做法用三次：容器加提供者

三個需求共用同一種結構，新功能才不會各長各的，也不會互相依賴：

| 容器（核心，一直都在） | 提供者（extension，可以各自移除） | 使用者看到的 |
|---|---|---|
| 待處理 | agent 的狀態、核可、AI review、**請我 review 的 MR** | 有哪些事等我 |
| 改動分頁 | 每一回合的快照、**MR** | 改了什麼、我的意見 |
| 裝置分頁（新） | **iOS 模擬器**、**Android 模擬器** | 在哪裡跑、長什麼樣 |

- 容器只認得資料（一列、一組改動、一台裝置），不認得是誰給的。提供者彼此不知道對方存在。
- 移除一個提供者，容器少一種內容；全部移除，那個分頁就不出現。
- 提供者只交資料與動作，畫面由容器畫，所以外觀與操作自然一致。

## MR review

### 使用者的路徑

「改動分頁」指選到 session 時看每一回合改動的那一個，不是 Git 分頁裡的「改動」區。

```
待處理                       改動分頁                          中間區
┌───────────────────┐      ┌──────────────────────────┐    ┌──────────────────────┐
│ 請你 review        │ ───▶ │ [這段對話] [#42 購物車]    │ ─▶ │ 同一個 diff 畫面       │
│ #42 購物車改樂觀更新 │      │ main ← feature/cart      │    │ 12 │ - 舊的           │
│ shop-web · mei     │      │ ☑ src/Cart.tsx         M │    │ 12 │ + 新的           │
└───────────────────┘      │ ☐ src/api.ts        2 則 │    │    ┌ mei：這裡少一步 ┐ │
                           │                          │    │    └ 我：（還沒送）  ┘ │
                           │ 3 則還沒送   [送出 review…] │    └──────────────────────┘
                           └──────────────────────────┘
```

1. 待處理多一種「請你 review」，點了選到那個 repo、打開改動分頁裡的那個 MR。GitHub 分頁點 MR 也到同一個地方。
2. 檔案列與每一回合的一樣，多一個「看過了」的勾。檔案之後又改了，勾會自己拿掉。
3. 中間是現在的 diff 畫面。別人還沒解決的留言顯示在那一行下面；點行號寫意見，跟現在一樣。
4. 「送出 review…」選結論（只留言、核准、要求修改）並寫總評，整份成為**一張**核可卡片，核可後一次送出。

出口看這組改動是誰的：

| 看的是 | 主要的出口 | ⋯ 裡 |
|---|---|---|
| 這段對話的改動 | 送給 agent | 送出 review（分支有 MR 時） |
| 我的 MR | 送給 agent | 送出 review |
| 別人的 MR | 送出 review | 讓 AI review；不提供「送給 agent」 |

### 核心概念：一組改動

```rust
/// 一組可以看、可以留意見的改動
struct ChangeSet {
    title: String,
    /// 給 diff 畫面看的 commit
    commit: String,
    /// 真正的起點與終點：讀程式碼、送出時用
    base: String,
    head: String,
    owner: Owner,
}

/// 意見屬於誰，決定程式碼從哪裡讀、能送去哪裡
enum Owner {
    Worktree(PathBuf),
    Request { host: String, repo: String, number: u64 },
}
```

- **看**：每一回合的快照早就把一段改動寫成一個 commit，用一般的 commit 檢視顯示（`am_git::snapshot::change`）。MR 照做：
  `commit-tree <head 的 tree> -p <merge-base>`。起點一定用 merge-base，不是 base 分支的最新版，否則會混進別人的改動。
  畫面顯示 MR 編號與真正的 head，不顯示這個合成的 hash。
- **取得**：`git fetch` 對方的 `refs/pull/<n>/head`（GitLab 是 `refs/merge-requests/<n>/head`）與 base 分支，不切換分支、不動工作目錄，也不用開 worktree。
  放在自己的 `refs/agent-management-mr/`，不跟 session 的快照混在一起；MR 關閉而且沒有還沒送的意見時刪掉。
  Orca 是逐檔向 GitHub API 要內容，所以需要快取與額度控管；用 git 就不需要，離線也能看。
- **寫意見（要先改的地方）**：現在 `remark::place` 讀工作目錄的檔案、刪掉的行讀 `HEAD`，`remark::review` 用目前分支找 MR。看別人的 MR 時會抓錯程式碼、送錯 MR。
  意見要記 `Owner` 與寫的時候的 head，程式碼從那個 commit 讀；`comments.json` 升到版本 3，舊的都算 `Worktree`。
  head 往前走之後，用現有的內容比對找回原來的位置。

### 送出

- 核可多一個分類 `github:submit-review`，內容是結論、總評與全部行內意見。
- GitHub 用 `POST /repos/{owner}/{repo}/pulls/{n}/reviews` 一次建立整份（`commit_id`、`event`、`comments[]`），對方只收到一次通知。
  現在是一則意見一張卡、各送一次，改掉之後 Git 改動的「當成 MR review」也走這裡。
- 放進卡片前先確認每一行都在 MR 的 diff 裡；不在的併進總評並附上程式碼，避免整份被拒。刪掉的行可以留在 `LEFT` 那一側，不必再改成一般留言。
- 送出前 head 又變了就不送，卡片寫明要再看一次。
- GitLab 之後再做：先一則一則建立 draft note，再 `bulk_publish`。中途失敗時還沒公開，刪掉這次建立的再重來；
  只發佈自己這次建立的（`ids`，GitLab 19.7 起），舊版沒有這個參數，使用者原本就有草稿時不做。核准另外送。

### 待處理改成通用來源

- `Entry` 自己帶「打開哪裡」（session、資料夾的某個分頁與項目、設定頁），取代 `gui/main/monitors/attention.rs` 裡逐種類的判斷。
- 來源登記成一張表（哪個 extension、怎麼收集），視窗與命令列 `waiting` 用同一張。`actions/session/attention.rs` 已經 388 行，先拆開。
- 來源**只讀本機**：GitHub 由背景查好寫進 cache。一次 `gh search prs --review-requested=@me --state=open` 查全部，再對應到匯入的 repo，不逐個 repo 問。
  沒匯入的 repo 不列。

### 耦合檢查

| 移除 | 少了什麼 | 其他照舊 |
|---|---|---|
| `github` | GitHub 的 MR 與待處理 | 每一回合、GitLab |
| `review`（新，MR review） | 改動分頁的 MR、「請你 review」 | GitHub 分頁點 MR 回到用瀏覽器開 |
| `snapshots` | 每一回合 | MR 照看 |
| `comments` | 寫意見、送出 | 還是能看 MR 的 diff 與別人的留言 |
| `approval` | 送出 review | 看、寫意見、送給 agent |

照現有的 `src/cli/e2e/plugins/mod.rs` 逐項測。

### Orca 的做法與差別

| | Orca | 這裡 |
|---|---|---|
| 看 PR | 另外的 PR 頁；檔案轉成跟本機 diff 一樣的格式，共用一部分 diff 元件 | 就在改動分頁，整個 diff 畫面共用 |
| 送出整份 review | 開 GitHub 的網頁送 | 在 App 裡，一張核可卡片 |
| 看過了 | 寫回 GitHub | 先只記在本機，內容變了自動取消 |
| 多家平台 | 一個 `ForgeProvider` 介面，用「支援什麼」區分 | 同樣的做法，沿用 `am_forge::Forge` |

## iOS 與 Android 模擬器

### Orca 怎麼做

- 一個 `EmulatorBackend` 介面，iOS 與 Android 各一個實作，不支援的能力用旗標標出來（例：安裝、權限、logcat 只有 Android 有）。
- 每個 worktree 記一台「目前的裝置」。agent 用命令列（`emulator tap｜type｜ax…`）操作，另外教它一份 skill。座標一律 0～1，不用像素。
- **iOS**：包一個 npm 工具 [serve-sim](https://github.com/EvanBacon/serve-sim)（Apache-2.0，固定 0.1.50 並自己打 patch），由它抓畫面、送觸控。
- **Android**：自己接 `adb` 與 scrcpy 的 server（2.4），把 H.264 交給瀏覽器解碼。
- 模擬器本身都不附：找不到就告訴使用者去裝 Xcode 或 Android Studio。預設開著，可以在設定裡關掉。

這部分連測試約 1.7 萬行，很多花在即時畫面與輸入。要避開的：

- serve-sim 需要 Node 20 以上、Apple Silicon，用的是私有介面。Xcode 27 的 Device Hub 開著時觸控與鍵盤會失效，Orca 只能請使用者關掉它。
- scrcpy server 下載後只檢查檔案大小。這裡要固定 SHA-256。
- 關掉面板時，Android 模擬器即使是使用者自己開的也會被關掉。這裡只關自己開的。

### 設計

- 兩個獨立的 extension：`ios-simulator`、`android-emulator`。共用 `crates/features/device` 的介面，跟 GitHub、GitLab 共用 `am-forge` 一樣。
- 只有一個「裝置」分頁，兩家的裝置列在一起，不再多兩個圖示。資料夾看得出是 iOS 或 Android 專案、而且找得到工具時才出現。
- 只能內建，不能放市集：沙箱裡的 extension 不能執行 `xcrun`、`adb`，也不能放即時畫面。
- 一個 worktree 一台裝置：同一個 App 的兩個版本裝在同一台會互相蓋掉。
- 這個 App 不幫使用者安裝 Xcode、Android SDK 或模擬器映像，只說明缺什麼。

### 第一步：不用第三方，接上「驗收」

`simctl` 與 `adb` 就能做的：列出、開機、安裝、啟動、開連結、截圖、關機。命令列是 `device list｜boot｜install｜launch｜open｜screenshot｜shutdown`。

重點不在操作裝置，而是跟現有流程接起來：agent 做完，在自己 worktree 的裝置上裝好、截圖，提出一張 iOS 或 Android 的驗收卡片。
核可的分類早就有這兩種，也已經會列在待處理。要加的只有卡片上的截圖，與「在裝置上打開」按鈕。背景執行只放行列出與截圖，其他照一般的權限確認。

### 第二步：即時畫面（實驗）

| | 做法 | 代價 |
|---|---|---|
| 系統的視窗 | 按一下叫出 Simulator 或模擬器自己的視窗 | 不在 App 裡，但不用維護任何東西 |
| iOS：serve-sim | 它自帶網頁，放進現有的網頁區 | 要 Node；網頁區一次只有一頁，要決定怎麼跟使用者開的網頁共存 |
| Android：scrcpy 加原生解碼 | 用系統的影片解碼畫在一塊原生視圖上，跟網頁區同樣疊法 | 要寫 scrcpy 協定與輸入 |
| Android：scrcpy 加網頁解碼 | 跟 Orca 一樣用 WebCodecs | WKWebView 對本機網址能不能用還沒確認 |

先用「系統的視窗」。實驗要回答的是：延遲、CPU、Xcode 27 下能不能輸入。結果好再決定要不要做進 App。

## 順序

| 階段 | 內容 | 依賴 |
|---|---|---|
| 1（已完成） | 在 App 裡看 GitHub 的 MR、留意見、整份送出 | — |
| 2（已完成） | 待處理改成通用來源，列出請我 review 的 | 1 |
| 3（已完成） | 裝置分頁與驗收截圖 | — |
| 4 | 即時畫面實驗 | 3，與裝好的 Xcode／Android Studio |

GitLab 的 review 也已經做好；試過哪些看 [MR 那一頁](../guide/review.md#github-與-gitlab)。
