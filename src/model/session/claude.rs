//! 組出啟動 Claude Code 要用的參數。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use super::Session;
use crate::system::config::Claude;

/// 附加到系統提示詞：使用者看的是對話裡最後一則訊息
pub const INSTRUCTIONS: &str = "You are running under Agent Management. The user reads only your final message, not your reasoning or intermediate output. \
Make the final message self-contained, in the user's language: what you did, how you verified it (say so if you ran nothing), and any question you need answered. \
When you find follow-up work you will not do now, record it with the `todo` skill (agent-management:todo) if it is available. \
Unless the user told you to do it directly, propose anything that leaves this machine (push, pull request, comment, merge, issue, ticket) \
with the `approval` skill (agent-management:approval) if it is available, instead of doing it yourself.";

/// Claude Code 用它決定回報的呼叫端（沒有文件，2026-12-18 實測）
pub const ENTRYPOINT_ENV: &str = "CLAUDE_CODE_ENTRYPOINT";

/// 設定 `claude.entrypoint` 對應的值；`None` 是不設。只給本程式自己的名稱，不冒用別的用戶端
/// （`cli` 在 `--print` 下本來也會被改回 `sdk-cli`）
pub fn entrypoint(config: &Claude) -> Option<&'static str> {
    (config.entrypoint == "agent-management").then_some("agent-management")
}

/// 包成 shell 的單引號字串
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// 系統提示裡隨時會變的段落（git 狀態、時間等）改放進第一則訊息，每次接續的前綴才一致、快取才命中。
/// 新版 Claude Code 才有，用之前要確認（`system::claude::supports`）
pub const STABLE_PROMPT_FLAG: &str = "--exclude-dynamic-system-prompt-sections";

/// 這個 session 自己選的模型與 effort 蓋過設定
pub fn for_session(config: &Claude, session: &Session) -> Claude {
    let mut chosen = config.clone();
    if let Some(model) = &session.model {
        chosen.model = Some(model.clone());
    }
    if let Some(effort) = &session.effort {
        chosen.effort.clone_from(effort);
    }
    chosen
}

fn common(config: &Claude, stable_prompt: bool) -> Vec<String> {
    let mut args = vec!["--append-system-prompt".to_owned(), INSTRUCTIONS.to_owned()];
    if stable_prompt {
        args.push(STABLE_PROMPT_FLAG.to_owned());
    }
    if let Some(model) = &config.model {
        args.extend(["--model".to_owned(), model.clone()]);
    }
    if !config.effort.is_empty() {
        args.extend(["--effort".to_owned(), config.effort.clone()]);
    }
    args.extend(config.extra_args.iter().cloned());
    args
}

/// 載入外掛資料夾的旗標；舊版 Claude Code 沒有，用之前要確認（`system::claude::supports`）
pub const PLUGIN_FLAG: &str = "--plugin-dir";
/// 本程式給每個啟動的 claude 帶的外掛（只在那一次啟動生效，不寫進 `~/.claude`）：相對路徑與內容。內容裡的 `{CLI}` 換成命令列的路徑。
/// 最前面是它屬於哪個 plugin（空的是一定要有）
pub const PLUGIN_FILES: [(&str, &str, &str); 3] = [
    (
        "",
        ".claude-plugin/plugin.json",
        r#"{"name": "agent-management", "version": "1", "description": "Agent Management 提供的技能"}
"#,
    ),
    (
        "todo",
        "skills/todo/SKILL.md",
        r#"---
name: todo
description: 把工作中發現、之後要處理的事記到 Agent Management 右側欄的「待辦」，做完再勾掉。遇到要補的測試、要重構的地方、要追的問題、這次沒做完的後續工作，或使用者要你「記下來」時使用。
---

# 待辦

待辦是跟著資料夾的清單，使用者在 Agent Management 的右側欄「待辦」分頁看得到。由你自己填，不用等使用者交代。

下面的 `{CLI}` 是 Agent Management 的命令列，要照字面完整照抄；在這個 session 的工作資料夾執行，不要先 `cd` 到別處（待辦記在執行時所在的資料夾）。

## 指令

- 列出：`{CLI} todo list`（加 `--json` 給程式讀）
- 新增：`{CLI} todo add "一句話"`（`--parent <代號>` 加在某一項底下；`--kind <類型>`）
- 改類型：`{CLI} todo kind <代號> <類型>`。類型：`todo` 一般、`decision` 等使用者決定、`review` 等其他人 code review、`running` 你正在做
- 完成：`{CLI} todo done <代號>`（`--undo` 改回還沒完成）

## 規則

- 新增前先 `list`，已經有相同或相近的就不要再加。
- 一項一句話，動詞開頭，具體到別人看了就能動手，例：「補 `parse_files` 的空輸出測試」。
- 只記「這一次不會做完」的事；你馬上就要做的，直接做。
- 開始做某一項時改成 `running`；停下來時改成停住的原因（`decision`、`review`），或改回 `todo`。
- 這次做完了某一項就 `done`。使用者自己加的項目不要移除（不要用 `rm`、`clear`）。
- 不要把密碼、金鑰、個資寫進待辦。
- 在最後一則回覆提一下你新增了哪些待辦。
"#,
    ),
    ("approval", "skills/approval/SKILL.md", APPROVAL_SKILL),
];

const APPROVAL_SKILL: &str = r"---
name: approval
description: 要送到外面或難以收回的事先交給使用者核可：推送分支、開 PR／MR、留 review 或一般留言、核准、合併、關閉、開 issue、發 release、Jira 開單／留言／改狀態、請使用者驗收、提出功能或計畫。使用者沒有明確叫你直接做時，用這個而不是直接執行 git push、gh、glab、acli。
---

# 等待核可

你提出的項目會變成使用者在 Agent Management「核可」分頁看到的卡片。使用者核可後由 Agent Management 照卡片內容送出，你不用也不要自己再送。

下面的 `{CLI}` 是 Agent Management 的命令列，要照字面完整照抄；在這個 session 的工作資料夾執行，不要先 `cd` 到別處。

## 指令

- 提出：`{CLI} approval add <分類> --title '標題' --body '內容'`（內容可以多行；也可以寫到檔案再用 `--body-file <路徑>`）
- 看有沒有提過：`{CLI} approval list`（加 `--all` 含處理過的）、`{CLI} approval show <代號>`
- 全部分類：`{CLI} approval kinds`

## 各分類要給的

- `github:pr`、`gitlab:mr`：`--title`，內容寫說明，`[--base <分支>] [--branch <分支>] [--draft]`。先 commit 好；核可時會推送「提出當下」的 commit 再開
- `git:push`：`[--branch <分支>]`，只推送
- `github:pr-comment`、`github:review`、`github:approve`、`github:request-changes`、`github:pr-close`、`github:issue-comment`、`github:issue-close`：`--target <號碼>` 與內容。`github:review` 要留在某一行時加 `--file <路徑> --line <行> --commit <PR 最新的 commit>`
- `github:merge`、`gitlab:merge`：`--target <號碼> --commit <你看過的最新 commit> [--squash]`（GitHub 用 `gh pr view <號碼> --json headRefOid` 查）
- `gitlab:mr-comment`、`gitlab:approve`、`gitlab:mr-close`、`gitlab:issue-comment`、`gitlab:issue-close`：`--target <號碼>`，留言要有內容
- `github:issue`、`gitlab:issue`：標題與內容；`github:release`：`--target <tag> --title --body`
- `jira:issue`：`--project <代號> --type <類型> --title --body`；`jira:comment`：`--target <單號> --body`；`jira:transition`：`--target <單號> --status <狀態>`
- `acceptance:android｜ios｜web｜desktop｜other`：請使用者驗收。內容寫清楚怎麼打開、照什麼步驟看、預期看到什麼
- `proposal:feature｜improvement｜plan`：提出要不要做。核可後會把它交給你開始做

## 規則

- 提出前先 `list`，相同的不要重複提。一張卡片一件事。
- 內容就是會送出去的全文，用對方看得懂的語言；不要放密碼、金鑰、個資或本機路徑。
- 不要替使用者核可、退回或改卡片，也不要因為沒核可就改用別的方法送出。
- 被退回時你會收到原因；改好再提一次新的。
- 在最後一則回覆說你提了哪些、在等使用者核可。
";

/// 任務後面接上附件：給絕對路徑，請 agent 用 Read 工具看（圖片也一樣）
pub fn with_attachments(prompt: &str, files: &[PathBuf]) -> String {
    if files.is_empty() {
        return prompt.to_owned();
    }
    let list: Vec<String> = files.iter().map(|file| format!("- {}", file.display())).collect();
    format!("{}\n\n附件（絕對路徑，用 Read 工具看；圖片也是）：\n{}", prompt.trim_end(), list.join("\n"))
}

/// 對話已經存在就接續，否則用指定的 id 建立
fn session_args(id: &str, exists: bool) -> [String; 2] {
    let flag = if exists { "--resume" } else { "--session-id" };
    [flag.to_owned(), id.to_owned()]
}

/// 背景執行沒人能按確認，明講沒有人回答權限提示；新版 Claude Code 才有，用之前要確認（`system::claude::supports`）。
/// 舊版的 `--print` 本來就不會停下來等
pub const NO_PROMPTS: [&str; 2] = ["--permission-prompts", "none"];

/// 無頭執行的參數；提示詞從 stdin 給
pub fn headless_args(config: &Claude, id: &str, exists: bool, stable_prompt: bool) -> Vec<String> {
    let mut args = vec![
        "--print".to_owned(),
        // 結果裡才有被拒絕的動作清單（`parse_output`）
        // 一行一個事件：結果在最後，額度狀態是中間的 `rate_limit_event`（`model::usage::limits`）
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--verbose".to_owned(),
        "--permission-mode".to_owned(),
        config.permission_mode.clone(),
    ];
    args.extend(session_args(id, exists));
    args.extend(common(config, stable_prompt));
    args
}

/// 在終端機接手的參數
pub fn terminal_args(
    config: &Claude,
    id: &str,
    exists: bool,
    prompt: Option<&str>,
    stable_prompt: bool,
) -> Vec<String> {
    let mut args = session_args(id, exists).to_vec();
    args.extend(common(config, stable_prompt));
    if let Some(prompt) = prompt {
        // `--` 之後的不會被當成參數
        args.extend(["--".to_owned(), prompt.to_owned()]);
    }
    args
}

/// `--print --output-format stream-json` 的結果
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub reply: String,
    /// 因為需要確認而被拒絕的動作，一個一行
    pub denied: Vec<String>,
    pub failed: bool,
}

/// 讀無頭執行的輸出；不是 JSON（例：執行就失敗）時回傳 `None`
pub fn parse_output(text: &str) -> Option<Output> {
    let value = text.lines().rev().find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        value.get("result").is_some().then_some(value)
    })?;
    let failed = value.get("is_error").and_then(serde_json::Value::as_bool).unwrap_or_default();
    let reply = value.get("result").and_then(|one| one.as_str()).unwrap_or_default().to_owned();
    let denied = value
        .get("permission_denials")
        .and_then(|one| one.as_array())
        .map_or_default(|all| all.iter().map(denial).collect());
    Some(Output { reply, denied, failed })
}

fn denial(item: &serde_json::Value) -> String {
    let tool = item.get("tool_name").and_then(|one| one.as_str()).unwrap_or("工具");
    let input = item.get("tool_input");
    let detail = ["command", "file_path", "url", "pattern", "path"]
        .iter()
        .find_map(|key| input.and_then(|one| one.get(*key)).and_then(|one| one.as_str()))
        .map_or_else(|| input.map_or_default(ToString::to_string), str::to_owned);
    format!("{tool}：{}", detail.chars().take(120).collect::<String>())
}

/// Claude Code 的設定資料夾
pub fn config_directory(home: &Path) -> PathBuf {
    env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| home.join(".claude"), PathBuf::from)
}

/// Claude Code 是否已經存下這段對話（`<設定目錄>/projects/<工作目錄>/<id>.jsonl`）
pub fn conversation_exists(home: &Path, id: &str) -> bool {
    let file = format!("{id}.jsonl");
    fs::read_dir(config_directory(home).join("projects"))
        .is_ok_and(|entries| entries.filter_map(Result::ok).any(|entry| entry.path().join(&file).is_file()))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{headless_args, terminal_args};
    use crate::system::config::Claude;

    #[test]
    fn every_launch_keeps_the_system_prompt_stable_for_the_cache() {
        let config = Claude::default();
        let flag = "--exclude-dynamic-system-prompt-sections".to_owned();
        assert!(headless_args(&config, "id", true, true).contains(&flag));
        assert!(terminal_args(&config, "id", true, None, true).contains(&flag));
    }

    #[test]
    fn only_our_own_name_can_be_reported() {
        for (value, expected) in [("default", None), ("cli", None), ("agent-management", Some("agent-management"))] {
            let config = Claude { entrypoint: value.to_owned(), ..Claude::default() };
            assert_eq!(super::entrypoint(&config), expected, "{value}");
        }
    }

    #[test]
    fn attachments_are_listed_after_the_task() {
        let files = [PathBuf::from("/a/b.png"), PathBuf::from("/c d/e.txt")];
        assert_eq!(super::with_attachments("看一下", &[]), "看一下");
        assert_eq!(
            super::with_attachments("看一下\n", &files),
            "看一下\n\n附件（絕對路徑，用 Read 工具看；圖片也是）：\n- /a/b.png\n- /c d/e.txt"
        );
    }

    #[test]
    fn denied_actions_come_from_the_json_result() {
        let text = r#"warning
{"result":"沒辦法","permission_denials":[{"tool_name":"WebFetch","tool_input":{"url":"https://example.com","prompt":"x"}},{"tool_name":"Bash","tool_input":{"command":"rm -r x"}}]}"#;
        let output = super::parse_output(text).unwrap();
        assert_eq!(output.reply, "沒辦法");
        assert_eq!(output.denied, ["WebFetch：https://example.com", "Bash：rm -r x"]);
        assert!(super::parse_output("boom").is_none());
    }

    #[test]
    fn permission_mode_is_only_forced_headless() {
        let config = Claude::default();
        let headless = headless_args(&config, "id", false, false);
        let terminal = terminal_args(&config, "id", true, Some("-x"), false);
        assert!(terminal.ends_with(&["--".to_owned(), "-x".to_owned()]));
        assert!(headless.windows(2).any(|pair| pair == ["--session-id", "id"]));
        assert!(headless.contains(&"--permission-mode".to_owned()));
        assert!(terminal.windows(2).any(|pair| pair == ["--resume", "id"]));
        // 舊版不認得的旗標不能帶
        assert!(!headless.contains(&super::STABLE_PROMPT_FLAG.to_owned()));
        assert!(!terminal.contains(&"--permission-mode".to_owned()));
    }
}
