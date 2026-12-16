# Agent Management

在 Mac 上同時跑多個 Claude Code agent。每個任務有自己的 git 分支與 worktree，agent 在背景無頭執行，
你只看它最後交出的固定格式回報；想親自接手時，才在終端機用 `claude --resume` 打開那段對話。

## 功能

- **開新任務**：選 repo、寫任務，從目前的 `HEAD` 開 `agent/<名稱>` 分支與 worktree，背景執行。
- **結果回報**：狀態（完成／等你回覆／卡住／失敗）、摘要、改動、驗證、問題、下一步。格式不對時會要求 agent 重寫一次。
- **回覆**：不開終端機，直接送下一段指示在背景執行。
- **在終端機開啟**：在該 worktree 接手對話。預設用 macOS 的「終端機」，可以換。agent 還在跑時會先停掉。
- **移除**：刪掉 worktree 與紀錄，分支保留。

## 安裝與使用

需要 [mise](https://mise.jdx.dev/) 與已登入的 [Claude Code](https://claude.com/claude-code)。

```sh
mise trust && mise install
mise run package        # 打包成 Agent Management.app，裝到 ~/Applications
```

命令列版：

```sh
mise run app -- new --repo <repo 路徑> "任務內容"
mise run app -- list
mise run app -- show <id>          # id 打開頭幾碼即可
mise run app -- send <id> "回覆"
mise run app -- open <id>          # --stop：還在跑時先停掉
mise run app -- stop <id>
mise run app -- rm <id>            # 只預覽；--apply 執行，--force 連未 commit 的改動一起刪
```

## 設定

`~/.config/agent-management/config.toml`，沒有這個檔時全用預設值：

```toml
[terminal]
# 不經 shell；{script} 會換成啟動腳本的路徑
command = ["open", "-a", "Terminal", "{script}"]
# command = ["open", "-a", "iTerm", "{script}"]
# command = ["open", "-na", "Ghostty", "--args", "-e", "{script}"]

[claude]
program = "claude"
# model = "opus"
# 背景執行時的權限模式
permission_mode = "acceptEdits"
extra_args = []          # 例：["--allowedTools", "Bash(cargo *)"]

[worktree]
directory = ".claude/worktrees"   # 相對路徑以 repo 根目錄為準
```

## 已知限制

- 只支援 Claude Code。
- 背景執行沒有人可以按權限確認：預設 `acceptEdits` 下可以改檔，但需要確認的指令（多數 shell 指令）會被拒絕。
  要讓 agent 跑測試，用 `extra_args` 的 `--allowedTools` 放行，或改 `permission_mode`。
- 背景執行不會出現 Claude Code 的資料夾信任提示，只用在你信任的 repo。
- 在終端機接手時，第一次可能要回答資料夾信任提示。
- 在終端機裡的對話，只有 agent 交出格式正確的回報時才更新畫面。
- 視窗裡不能移除有未 commit 改動的 worktree，要用 `rm <id> --apply --force`。
- iTerm、Ghostty 的設定範例沒有實測過。

## 授權

MIT（見 [LICENSE](LICENSE)）。

視窗介面用 [Slint](https://slint.dev/) 建置，依 Slint 的 Royalty-free License 使用；
MIT 授權只涵蓋這個 repo 的程式碼。條款見 [slint.dev/terms-and-conditions](https://slint.dev/terms-and-conditions)。
