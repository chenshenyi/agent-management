# 本機資訊

- 進 git 的檔案（程式、文件、CLAUDE.md、rules）不寫本機的絕對路徑、使用者名稱、帳號、密鑰，或只在某台機器成立的做法。
  例外是這個工具本身的約定：XDG 位置（`~/.config`、`~/.local/share`、`~/.local/state`、`~/.cache` 底下的 `agent-management*`）、
  Claude Code 的位置（`~/.claude/`、`~/.claude.json`，後者只看信任紀錄，也只在使用者確認後寫那一個欄位）核可過的排程（`~/Library/LaunchAgents`）與安裝位置 `~/Applications`。
- 需要本機資訊時在執行當下取得，不寫死、也不在建置時編進執行檔。
- 個人的 mise 覆寫用 gitignored 的 `*.local.toml`，不改共用設定。
- commit 前的 hook 用 betterleaks 掃描密鑰（`mise run secrets:staged`，規則在 `.config/git/betterleaks.toml`；放行項目要寫理由）。
