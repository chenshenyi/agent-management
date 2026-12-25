# 用量、費用與狀態列

![用量頁：目前 session 用了 34%，本週用了 52%，條上的線是時間已過的比例](../images/usage.png)

## 額度

底部狀態列左邊顯示目前額度，例：`session 4% 18:20`、`week 65% 2d4h`（名稱、已用比例、重置時間或剩餘時間）。點一下打開用量頁：

- 最上面是訂閱額度：目前 session（5 小時）與本週已用百分比、下次重置、剩餘時間、這段期間本機用掉的 token。條上的線標出時間已過多少，條比線長就是用得比時間快。
- 下面是最近 14 天、各模型、各資料夾的用量，讀本機的 Claude Code 對話紀錄，含不是從本程式開的。

視窗開著時每兩分鐘用 `claude -p /usage` 查一次，不呼叫模型；也可以按「重新整理」。

## 本程式多用了多少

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

排程的 Agent 快速指令與核可後的提案也會送訊息給 agent，跟平常送出一樣算。

## 背景執行的 5 小時額度可能扣得比較快

多人回報同樣的 token 量，`claude -p`（回報 `sdk-cli`）比互動模式多扣約 1.5～3 倍的 5 小時額度，週額度不受影響
（[claude-code#97074](https://github.com/anthropics/claude-code/issues/97074)，2026-12-18 時仍開著、沒有官方說明；本程式沒有自己量過倍率）。

`claude.entrypoint = "agent-management"` 改用本程式的名稱回報，回報指出扣法會跟互動模式相同。它用的是沒有文件的環境變數，
如果這個加權是刻意的，改名稱可能被視為規避使用限制（[#107106](https://github.com/anthropics/claude-code/issues/107106) 在問，尚無答覆），所以預設不開。

## 會不會多收費

本程式不使用 API key。只用訂閱帳號、且沒開 extra usage 時，上面這些只消耗額度，不會多收費；
開了 extra usage，或環境裡有 `ANTHROPIC_API_KEY`（從終端機接手時會沿用），超出的部分才會計費。

## 狀態列右邊

這兩格是市集裡的 extension，在「設定 → 核心 extension → 可安裝」安裝，安裝時勾它要的權限。

- **不休眠**（`awake`）：點開選「螢幕保持亮」或「螢幕可關閉」，再選一次勾選中的就恢復照系統設定。只在視窗開著時有效（用 `caffeinate`，不改 `pmset`）。
  命令列是 `extension action awake display｜system｜off`，視窗要開著。
- **系統效能**（`system`）：顯示 CPU 使用率，點開看記憶體、磁碟空間與讀寫、網路上下行、電池與耗電。沒給「磁碟可用空間」的權限時，可用空間不含系統可以清掉的部分，比 Finder 顯示的小。
  命令列是 `extension status system`。
