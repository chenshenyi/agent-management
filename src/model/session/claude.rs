//! 組出啟動 Claude Code 要用的參數。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::Session;
use crate::system::config::Claude;
use am_chat::approval::PLAN_TOOL;
use am_core::locale::{Msg, fixed, msg, tr};
use am_core::trf;

/// 附加到系統提示詞：使用者看的是對話裡最後一則訊息
pub const INSTRUCTIONS: &str = "You are running under Agent Management. The user reads only your final message, not your reasoning or intermediate output. \
Make the final message self-contained, in the user's language: what you did, how you verified it (say so if you ran nothing), and any question you need answered. \
When you find follow-up work you will not do now, record it with the `todo` skill (agent-management:todo) if it is available. \
Unless the user told you to do it directly, propose anything that leaves this machine (push, pull request, comment, merge, issue, ticket) \
with the `approval` skill (agent-management:approval) if it is available, instead of doing it yourself. \
Run builds, whole test suites and other commands that keep the CPU or memory busy through the `heavy` skill (agent-management:heavy) if it is available.";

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
    if let Some(mode) = &session.permission_mode {
        chosen.permission_mode.clone_from(mode);
    }
    chosen
}

/// `--settings` 只能帶一份：把本程式要的跟使用者在 `extra_args` 裡自己寫的合在一起。
/// 使用者寫的讀不懂，或 `edit` 放不進去時整份照原本的
fn edit_settings(args: Vec<String>, edit: impl FnOnce(&mut Map<String, Value>) -> Option<()>) -> Vec<String> {
    const FLAG: &str = "--settings";
    let mut own = Map::new();
    let mut rest = Vec::with_capacity(args.len());
    let mut all = args.iter();
    while let Some(arg) = all.next() {
        let given = if arg == FLAG { all.next() } else { None };
        let given = given.map(String::as_str).or_else(|| arg.strip_prefix(FLAG)?.strip_prefix('='));
        let Some(given) = given else {
            rest.push(arg.clone());
            continue;
        };
        let text = if given.trim_start().starts_with('{') { Ok(given.to_owned()) } else { fs::read_to_string(given) };
        match text.ok().and_then(|text| serde_json::from_str(&text).ok()) {
            Some(Value::Object(found)) => own = found,
            _ => return args,
        }
    }
    if edit(&mut own).is_none() {
        return args;
    }
    // 放最前面：後面可能有可變長的旗標（`--allowedTools`）
    [FLAG.to_owned(), Value::Object(own).to_string()].into_iter().chain(rest).collect()
}

/// 帶上輸出風格與放行的規則；放不進去時不帶（規則沒帶到只是照樣會問）
pub fn with_settings(args: Vec<String>, style: Option<&str>, rules: &[String]) -> Vec<String> {
    if style.is_none() && rules.is_empty() {
        return args;
    }
    edit_settings(args, |fields| {
        if let Some(style) = style {
            fields.insert("outputStyle".to_owned(), style.into());
        }
        if !rules.is_empty() {
            let permissions = fields.entry("permissions").or_insert_with(|| Value::Object(Map::new()));
            let allow = permissions.as_object_mut()?.entry("allow").or_insert_with(|| Value::Array(Vec::new()));
            allow.as_array_mut()?.extend(rules.iter().map(|rule| rule.as_str().into()));
        }
        Some(())
    })
}

/// 這一次不執行任何 hook。目標（`/goal`）也是靠 hook 追的，所以臨時副本不會跟著追原本的目標
pub fn without_hooks(args: Vec<String>) -> Vec<String> {
    edit_settings(args, |fields| {
        fields.insert("disableAllHooks".to_owned(), true.into());
        Some(())
    })
}

/// 不載入這些技能，也不連這些 MCP 伺服器；都沒有時照原本的
pub fn without(args: Vec<String>, skills: &[String], servers: &[String]) -> Vec<String> {
    if skills.is_empty() && servers.is_empty() {
        return args;
    }
    edit_settings(args, |fields| {
        if !skills.is_empty() {
            let own = fields.entry("skillOverrides").or_insert_with(|| Value::Object(Map::new()));
            own.as_object_mut()?.extend(skills.iter().map(|name| (name.clone(), "off".into())));
        }
        if !servers.is_empty() {
            let own = fields.entry("deniedMcpServers").or_insert_with(|| Value::Array(Vec::new()));
            own.as_array_mut()?.extend(servers.iter().map(|name| json!({ "serverName": name })));
        }
        Some(())
    })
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
/// 本程式給每個啟動的 claude 帶的外掛（只在那一次啟動生效，不寫進 `~/.claude`）：相對路徑與內容。內容裡的 `{CLI}` 換成命令列的路徑，`{ABOUT}` 是說明。
/// 最前面是它屬於哪個 plugin（空的是一定要有；空白隔開的是有任一個在用就要）
pub const PLUGIN_FILES: [(&str, &str, Msg); 5] = [
    (
        "",
        ".claude-plugin/plugin.json",
        fixed(
            r#"{"name": "agent-management", "version": "1", "description": "{ABOUT}"}
"#,
        ),
    ),
    (
        "todo",
        "skills/todo/SKILL.md",
        msg(r#"---
name: todo
description: Record things found while working that should be handled later in the To-do list in Agent Management's right sidebar, and check them off when done. Use it for tests to add, code to refactor, problems to follow up, work left unfinished this time, or when the user asks you to note something down.
---

# To-do

To-dos are a list that belongs to a folder. The user sees them on the To-do tab in the right sidebar of Agent Management. Fill it in yourself; you do not have to wait to be asked.

`{CLI}` below is the command line of Agent Management; copy it exactly as written. Run it in this session's working folder and do not `cd` elsewhere first (to-dos are stored for the folder you run it in).

## Commands

- List: `{CLI} todo list` (add `--json` for programs)
- Add: `{CLI} todo add "one sentence"` (`--parent <id>` adds it under an item; `--kind <type>`)
- Change type: `{CLI} todo kind <id> <type>`. Types: `todo` normal, `decision` waiting for the user to decide, `review` waiting for someone else's code review, `running` you are working on it
- Done: `{CLI} todo done <id>` (`--undo` marks it as not done again)

## Rules

- Run `list` before adding, and do not add something that is already there or nearly the same.
- One sentence per item, starting with a verb, specific enough for someone else to act on, e.g. “Add a test for empty output in `parse_files`”.
- Only record what will not be finished this time; if you are about to do it, just do it.
- When you start on an item, change it to `running`; when you stop, change it to the reason (`decision`, `review`) or back to `todo`.
- Mark an item `done` when you finish it. Do not remove items the user added (do not use `rm` or `clear`).
- Do not put passwords, keys or personal data in to-dos.
- Mention in your last reply which to-dos you added.
"#),
    ),
    ("approval", "skills/approval/SKILL.md", APPROVAL_SKILL),
    ("heavy", "skills/heavy/SKILL.md", HEAVY_SKILL),
    ("ios-simulator android-emulator", "skills/device/SKILL.md", DEVICE_SKILL),
];

const APPROVAL_SKILL: Msg = msg(r"---
name: approval
description: Hand anything that goes out or is hard to take back to the user for approval first: pushing branches, opening PRs/MRs, leaving review or ordinary comments, approving, merging, closing, opening issues, publishing releases, creating, commenting on or moving Jira issues, asking the user to test something, and proposing features or plans. Unless the user clearly told you to do it directly, use this instead of running git push, gh, glab or acli yourself.
---

# Approvals

What you propose becomes a card on the Approvals tab in Agent Management. Once the user approves it, Agent Management sends it exactly as written on the card. You do not have to, and must not, send it yourself.

`{CLI}` below is the command line of Agent Management; copy it exactly as written. Run it in this session's working folder and do not `cd` elsewhere first.

## Commands

- Propose: `{CLI} approval add <category> --title 'title' --body 'content'` (the content can have several lines; you can also write it to a file and use `--body-file <path>`)
- See what was proposed: `{CLI} approval list` (add `--all` to include handled ones), `{CLI} approval show <id>`
- All categories: `{CLI} approval kinds`

## What each category needs

- `github:pr`, `gitlab:mr`: `--title`, the description as content, `[--base <branch>] [--branch <branch>] [--draft]`. Commit first; approving pushes the commit from the moment you proposed it and then opens the PR/MR
- `git:push`: `[--branch <branch>]`, only pushes
- `github:pr-comment`, `github:review`, `github:approve`, `github:request-changes`, `github:pr-close`, `github:issue-comment`, `github:issue-close`: `--target <number>` and content. To leave a `github:review` on a line, add `--file <path> --line <line> --commit <latest commit of the PR>`
- `github:submit-review`: a whole review in one go: `--target <number> --verdict comment|approve|request-changes --commit <latest commit of the PR>` and the summary as content
- `github:merge`, `gitlab:merge`: `--target <number> --commit <latest commit you reviewed> [--squash]` (on GitHub, find it with `gh pr view <number> --json headRefOid`)
- `gitlab:mr-comment`, `gitlab:approve`, `gitlab:mr-close`, `gitlab:issue-comment`, `gitlab:issue-close`: `--target <number>`; comments need content
- `github:issue`, `gitlab:issue`: title and content; `github:release`: `--target <tag> --title --body`
- `jira:issue`: `--project <key> --type <type> --title --body`; `jira:comment`: `--target <issue key> --body`; `jira:transition`: `--target <issue key> --status <status>`
- `acceptance:android|ios|web|desktop|other`: ask the user to test something. Explain how to open it, which steps to follow and what to expect
- `proposal:feature|improvement|plan`: ask whether something should be done. Once approved, it is handed to you to start on

## Rules

- Run `list` before proposing, and do not propose the same thing twice. One thing per card.
- The content is sent in full as written. Use a language the reader understands, and leave out passwords, keys, personal data and local paths.
- Do not approve, send back or edit cards for the user, and do not send something another way because it was not approved.
- When something is sent back you are told why; fix it and propose it again as a new card.
- Say in your last reply what you proposed and that it is waiting for the user's approval.
");

const DEVICE_SKILL: Msg = msg(r"---
name: device
description: Build an iOS or Android app, run it on the simulator or emulator of this worktree, take screenshots and ask the user to accept it with those screenshots. Use it after changing an iOS or Android app, whenever you need to see the app running, or before asking the user to test it.
---

# Simulators and emulators

Each worktree has its own device, so two versions of the same app never overwrite each other. Do not use `xcrun simctl`, `adb` or `emulator` yourself to start, install on or shut down devices.

`{CLI}` below is the command line of Agent Management; copy it exactly as written. Run it in this session's working folder. Add `--platform ios` or `--platform android` when the project has both.

## Steps

1. Look: `{CLI} device list`
2. Start the device of this worktree: `{CLI} device boot`
3. Build the app with the project's own tools (run heavy builds through the `heavy` skill)
4. Install and start it: `{CLI} device install <path to .app or .apk>`, then `{CLI} device launch <bundle id or package name>`. A link can be opened with `{CLI} device open <url>`
5. Screenshot: `{CLI} device screenshot` prints the path of a PNG; look at it with the Read tool and check it shows what you meant
6. Ask for acceptance (the `approval` skill): `{CLI} approval add acceptance:ios --title 'title' --body 'what to try and what to expect' --target <bundle id> --attach <screenshot path>` (`acceptance:android` for Android; repeat `--attach` for more screenshots). `--target` is what “Open on the device” on the card starts: the bundle id or package name, or a link

## Rules

- If a tool or a device is missing, say what is missing. Do not install Xcode, the Android SDK, simulator images or other tools.
- Do not shut down or take over a device you did not start; `{CLI} device shutdown` only stops what was started here.
- Screenshots must not show passwords, keys or personal data.
");

/// 以前的版本寫進外掛資料夾、現在沒有了的技能
pub const RETIRED_SKILL: &str = "skills/pueue";

const HEAVY_SKILL: Msg = msg(r"---
name: heavy
description: Run commands that keep the CPU or memory busy through the queue of this computer, so that several agents do not overload it at once: full builds, whole test suites, linting a whole project, Docker image builds, bundling, large data processing, local model runs. Use it before running any such command, instead of running it directly.
---

# Heavy commands

Other agents work on this computer at the same time. Heavy commands wait in one line, and only a few run at once (one, unless the user changed it).

`{CLI}` below is the command line of Agent Management; copy it exactly as written.

## Commands

- Run: `{CLI} heavy run -- cargo test --workspace`. It waits for its turn, runs in the current folder with the current environment, prints the last 200 lines of output (`--lines <n>` for more) and succeeds only if the command did
- With shell syntax, pass one quoted argument: `{CLI} heavy run -- 'npm ci && npm run build'`
- Go on waiting: `{CLI} heavy wait <id>`
- Look: `{CLI} heavy list`, `{CLI} heavy log <id>`
- Give up on one you queued: `{CLI} heavy stop <id>`

## Rules

- `run` and `wait` return after 100 seconds at the latest. Exit code 3 with “has not ended yet” is not a failure: the command is still in line or running. Call `wait` with the id it printed until it ends, and never queue it again. If it was interrupted (for example, the computer restarted), queue it again when you still need the result. `--for 9m` waits longer; then also give the Bash tool a timeout of 600000.
- Do not finish your turn while a command whose result you need is still in the queue.
- Exception: when it says the queue is paused, waiting does not help. Do not resume the queue or run the command directly to get around it; tell the user the id and that the queue is paused, and finish your turn.
- Queue only heavy work that ends by itself. Run quick commands (git, searching, a single test, checking one file) directly, and never queue servers, watchers or anything that asks for input: they would block the line.
- One heavy job per call. Do not start heavy commands in the background to get around the line.
- Do not stop, clear, pause or reorder what others queued, and do not change how many run at once.
");

/// 任務後面接上附件：給絕對路徑，請 agent 用 Read 工具看（圖片也一樣）
pub fn with_attachments(prompt: &str, files: &[PathBuf]) -> String {
    if files.is_empty() {
        return prompt.to_owned();
    }
    let list: Vec<String> = files.iter().map(|file| format!("- {}", file.display())).collect();
    trf!(
        "{prompt}\n\nAttachments (absolute paths; look at them with the Read tool, images too):\n{list}",
        prompt = prompt.trim_end(),
        list = list.join("\n")
    )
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

/// 用對話的臨時副本問：不寫進原本的對話，執行中也能用
pub const ASIDE: [&str; 2] = ["--fork-session", "--no-session-persistence"];
/// 不給任何工具，也不連 MCP；`--tools` 是可變長的，後面要接別的旗標
pub const NO_TOOLS: [&str; 3] = ["--tools", "", "--strict-mcp-config"];

/// 在終端機接手的參數
pub fn terminal_args(
    config: &Claude,
    id: &str,
    exists: bool,
    mode: Option<&str>,
    prompt: Option<&str>,
    stable_prompt: bool,
) -> Vec<String> {
    let mut args = session_args(id, exists).to_vec();
    // 設定的權限模式是給背景執行的；這個 session 自己選的才帶進終端機
    if let Some(mode) = mode {
        args.extend(["--permission-mode".to_owned(), mode.to_owned()]);
    }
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
    /// 只規劃時寫好的計畫
    pub plan: Option<String>,
    pub failed: bool,
}

/// 讀無頭執行的輸出；不是 JSON（例：執行就失敗）時回傳 `None`
pub fn parse_output(text: &str) -> Option<Output> {
    let value = text.lines().rev().find_map(|line| {
        let value: Value = serde_json::from_str(line).ok()?;
        value.get("result").is_some().then_some(value)
    })?;
    let failed = value.get("is_error").and_then(Value::as_bool).unwrap_or_default();
    let reply = value.get("result").and_then(|one| one.as_str()).unwrap_or_default().to_owned();
    let refused = value.get("permission_denials").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let planned = |item: &&Value| item.get("tool_name").and_then(Value::as_str) == Some(PLAN_TOOL);
    let denied = refused.iter().filter(|item| !planned(item)).map(denial).collect();
    // 改過幾次的話最後一份才算
    let plan = refused.iter().rev().find(planned).and_then(|item| item.get("tool_input")?.get("plan")?.as_str());
    Some(Output { reply, denied, plan: plan.map(str::to_owned), failed })
}

fn denial(item: &Value) -> String {
    let tool = item.get("tool_name").and_then(|one| one.as_str()).unwrap_or_else(|| tr("Tool"));
    let input = item.get("tool_input");
    let detail = ["command", "file_path", "url", "pattern", "path"]
        .iter()
        .find_map(|key| input.and_then(|one| one.get(*key)).and_then(|one| one.as_str()))
        .map_or_else(|| input.map_or_default(ToString::to_string), str::to_owned);
    trf!("{tool}: {detail}", tool, detail = detail.chars().take(120).collect::<String>())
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
        assert!(terminal_args(&config, "id", true, None, None, true).contains(&flag));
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
            "看一下\n\nAttachments (absolute paths; look at them with the Read tool, images too):\n- /a/b.png\n- /c d/e.txt"
        );
    }

    #[test]
    fn a_plan_is_not_a_denied_action() {
        let text = r#"{"result":"ok","permission_denials":[{"tool_name":"ExitPlanMode","tool_input":{"plan":"old"}},{"tool_name":"ExitPlanMode","tool_input":{"plan":"new"}}]}"#;
        let output = super::parse_output(text).unwrap();
        assert_eq!((output.plan.as_deref(), output.denied.len()), (Some("new"), 0));
    }

    #[test]
    fn settings_are_merged_into_the_ones_the_user_wrote() {
        let args = |all: &[&str]| all.iter().map(|&one| one.to_owned()).collect::<Vec<_>>();
        let rules = args(&["Bash(b)"]);
        let own =
            args(&["--allowedTools", "X", "--settings", r#"{"permissions":{"allow":["Bash(a)"],"deny":["Y"]},"z":1}"#]);
        assert_eq!(super::with_settings(own.clone(), None, &[]), own);
        let merged = super::with_settings(own, Some("Learning"), &rules);
        assert_eq!(merged[0], "--settings");
        assert_eq!(merged[2..], args(&["--allowedTools", "X"]));
        let found: serde_json::Value = serde_json::from_str(&merged[1]).unwrap();
        let expected = serde_json::json!({ "outputStyle": "Learning", "z": 1, "permissions": { "allow": ["Bash(a)", "Bash(b)"], "deny": ["Y"] } });
        assert_eq!(found, expected);
        // 讀不懂的照使用者的
        for broken in [args(&["--settings", "{"]), args(&["--settings=/nowhere/settings.json"])] {
            assert_eq!(super::with_settings(broken.clone(), None, &rules), broken);
        }
    }

    #[test]
    fn hooks_are_turned_off_without_losing_the_other_settings() {
        let styled = super::with_settings(Vec::new(), Some("Learning"), &[]);
        let quiet = super::without_hooks(styled);
        let found: serde_json::Value = serde_json::from_str(&quiet[1]).unwrap();
        assert_eq!(
            (quiet.len(), found),
            (2, serde_json::json!({ "outputStyle": "Learning", "disableAllHooks": true }))
        );
    }

    #[test]
    fn denied_actions_come_from_the_json_result() {
        let text = r#"warning
{"result":"沒辦法","permission_denials":[{"tool_name":"WebFetch","tool_input":{"url":"https://example.com","prompt":"x"}},{"tool_name":"Bash","tool_input":{"command":"rm -r x"}}]}"#;
        let output = super::parse_output(text).unwrap();
        assert_eq!(output.reply, "沒辦法");
        assert_eq!(output.denied, ["WebFetch: https://example.com", "Bash: rm -r x"]);
        assert!(super::parse_output("boom").is_none());
    }

    #[test]
    fn permission_mode_is_only_forced_headless() {
        let config = Claude::default();
        let headless = headless_args(&config, "id", false, false);
        let terminal = terminal_args(&config, "id", true, None, Some("-x"), false);
        assert!(terminal.ends_with(&["--".to_owned(), "-x".to_owned()]));
        assert!(headless.windows(2).any(|pair| pair == ["--session-id", "id"]));
        assert!(headless.contains(&"--permission-mode".to_owned()));
        assert!(terminal.windows(2).any(|pair| pair == ["--resume", "id"]));
        // 舊版不認得的旗標不能帶
        assert!(!headless.contains(&super::STABLE_PROMPT_FLAG.to_owned()));
        assert!(!terminal.contains(&"--permission-mode".to_owned()));
        // 自己選了只規劃的，接手之後也不會直接動手
        let planning = terminal_args(&config, "id", true, Some("plan"), None, false);
        assert!(planning.windows(2).any(|pair| pair == ["--permission-mode", "plan"]));
    }
}
