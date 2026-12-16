# 安全性問題回報

Agent Management 會在你的 repo 開 worktree、無頭執行 agent、在終端機執行啟動腳本。下列問題請到 **Security → Report a vulnerability**
私下回報，不要開公開的 issue：

- agent 的回報、任務標題或路徑可以讓本程式執行非預期的指令。
- 未經使用者操作就放寬 agent 的權限。
- 遺失 worktree 裡的改動。
- repo 或 commit 歷史裡的密鑰或個人資料。

這是個人維護的專案，沒有固定的回應時間。只修 `master` 的最新版本。
