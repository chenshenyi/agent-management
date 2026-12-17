# 假資料與壓測

產生大量假的資料夾、git repo、worktree 與 session，量 Agent Management 的耗時。
假資料放在 `${XDG_CACHE_HOME:-~/.cache}/agent-management-bench/<名稱>/`，受測程式的四個 XDG 資料夾都指到那裡，
不碰你的資料，也不執行 claude。整個資料夾刪掉即可。

```sh
mise run bench -- generate --name m --repositories 1000 --empty-folders 2000 --worktrees 200 --sessions 1000
mise run bench -- measure --name m
mise run bench -- window --name m     # 用這份假資料開視窗
mise run bench -- path --name m
```

加 `--big-files 50000 --big-changed 2000` 會另外做一個大 repo，`measure` 多量右側欄背後的操作。

`measure` 量的是：

| 項目 | 意思 |
|---|---|
| `tree`、`list`、`root list` | 命令列從啟動到結束，跑三次取中位數 |
| 視窗掃描 | 掃資料夾加上列 worktree；視窗在背景做 |
| 每秒更新 | 讀所有狀態檔、組出側欄；視窗在背景做，兩次至少隔它四倍的時間 |

## 目前的數字

Apple 晶片的 Mac、release 版：

| 規模（repo／空資料夾／worktree／session） | 掃描 | 每秒更新 |
|---|---|---|
| 100／200／50／200 | 0.13 秒 | 7 ms |
| 1000／2000／200／1000 | 1.2 秒 | 51 ms |
| 5000／10000／500／10000 | 4.9 秒 | 0.50 秒 |

5000 repo 的規模下實際開視窗：閒置時介面最長停頓 17 ms，第一次載入完成時停約 0.3 秒；右側欄開著時點選 repo 44 ms、session 27 ms。

單一大 repo（5 萬個檔案、2000 個改動）：檔案樹 0.34 秒，只看改動、依名稱找、git 狀態各約 0.1 秒，
找不到任何結果的完整搜尋約 1 秒；Git 分頁列出 2000 個改動時介面最長停頓 18 ms。
取代預覽（走完整個 repo）約 1.2 秒，列 200 筆歷史約 0.03 秒。
