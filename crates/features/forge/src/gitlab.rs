//! GitLab 的 merge request：用使用者已經登入的 `glab` 唯讀查詢。

use std::path::Path;
use std::process::Command;

use serde_json::Value;

use am_core::paths;

use crate::{Forge, LATEST, MergeRequest, MrState};

/// `directory` 裡查 `branch` 最近一個 merge request 的命令；主機與專案由 `glab` 照 git remote 決定
#[must_use]
pub fn command(directory: &Path, branch: &str) -> Command {
    let mut command = tool(directory);
    command.args(["mr", "list", "--source-branch", branch, "--all", "--per-page", LATEST]).args([
        "--order",
        "created_at",
        "--sort",
        "desc",
        "--output",
        "json",
    ]);
    command
}

/// 在 `directory` 裡跑、不會停下來問話的 `glab`
#[must_use]
pub fn tool(directory: &Path) -> Command {
    let mut command = paths::command("glab");
    // 使用統計每次多送一個請求，總覽一次要問好幾十個
    let quiet = [("GLAB_NO_PROMPT", "1"), ("GLAB_CHECK_UPDATE", "false"), ("GLAB_SEND_TELEMETRY", "false")];
    command.current_dir(directory).envs(quiet).env("NO_COLOR", "1");
    command
}

/// `state` 與 `draft` 合起來的狀態
pub fn state(one: &Value) -> Option<MrState> {
    let draft = one.get("draft").and_then(Value::as_bool).unwrap_or(false);
    Some(match one.get("state")?.as_str()? {
        "opened" | "locked" if draft => MrState::Draft,
        "opened" | "locked" => MrState::Open,
        "merged" => MrState::Merged,
        _ => MrState::Closed,
    })
}

/// 別人從 fork 的同名分支（多半是 `main`）要合併進這個分支：分支名稱一樣，但不是這裡的分支
fn namesake(one: &Value) -> bool {
    let differs = |[left, right]: [&str; 2]| one.get(left) != one.get(right);
    differs(["source_project_id", "target_project_id"]) && !differs(["source_branch", "target_branch"])
}

/// 解析 `glab mr list --output json` 的輸出（GitLab API 的 merge request 陣列），取第一筆這個分支的
pub fn parse(json: &str) -> Option<MergeRequest> {
    let listed: Value = serde_json::from_str(json).ok()?;
    let first = listed.as_array()?.iter().find(|one| !namesake(one))?;
    let state = state(first)?;
    Some(MergeRequest {
        forge: Forge::GitLab,
        number: first.get("iid")?.as_u64()?,
        state,
        url: first.get("web_url").and_then(Value::as_str).unwrap_or_default().to_owned(),
        base: first.get("target_branch").and_then(Value::as_str).unwrap_or_default().to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::{Forge, MrState};

    #[test]
    fn reads_the_first_merge_request() {
        for (state, draft, expected) in [
            ("opened", false, MrState::Open),
            ("opened", true, MrState::Draft),
            ("locked", false, MrState::Open),
            ("merged", false, MrState::Merged),
            ("closed", true, MrState::Closed),
        ] {
            let json = format!(r#"[{{"id":900,"iid":12,"state":"{state}","draft":{draft},"web_url":"u"}}]"#);
            let found = parse(&json).unwrap();
            assert_eq!((found.forge, found.number, found.state), (Forge::GitLab, 12, expected), "{state}");
        }
        let fork = r#"{"iid":3,"state":"closed","source_branch":"main","target_branch":"main","source_project_id":2,"target_project_id":1}"#;
        assert_eq!(parse(&format!("[{fork}]")), None);
        let next = r#"{"iid":2,"state":"opened","source_branch":"main","target_branch":"stable","source_project_id":2,"target_project_id":1}"#;
        assert_eq!(parse(&format!("[{fork},{next}]")).unwrap().number, 2);
        assert_eq!(parse("[]"), None);
        assert_eq!(parse("No open merge requests"), None);
    }
}
