//! GitHub 的 pull request：用使用者已經登入的 `gh` 唯讀查詢。

use std::path::Path;
use std::process::Command;

use serde_json::Value;

use am_core::paths;

use crate::{Forge, LATEST, MergeRequest, MrState};

/// 在 `directory` 裡跑、不會停下來問話的 `gh`
pub fn tool(directory: &Path) -> Command {
    let mut command = paths::command("gh");
    command.current_dir(directory).env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
    command
}

/// `directory` 裡查 `branch` 最近一個 pull request 的命令
pub fn command(directory: &Path, branch: &str) -> Command {
    let mut command = tool(directory);
    command.args(["pr", "list", "--head", branch, "--state", "all", "--limit", LATEST]);
    command.args(["--json", "number,state,isDraft,url,isCrossRepository,headRefName,baseRefName"]);
    command
}

/// `state` 與 `isDraft` 合起來的狀態
pub fn state(one: &Value) -> Option<MrState> {
    let draft = one.get("isDraft").and_then(Value::as_bool).unwrap_or(false);
    Some(match one.get("state")?.as_str()? {
        "OPEN" if draft => MrState::Draft,
        "OPEN" => MrState::Open,
        "MERGED" => MrState::Merged,
        _ => MrState::Closed,
    })
}

/// 別人從 fork 的同名分支（多半是 `main`）要合併進這個分支：分支名稱一樣，但不是這裡的分支
fn namesake(one: &Value) -> bool {
    let fork = one.get("isCrossRepository").and_then(Value::as_bool).unwrap_or_default();
    fork && one.get("headRefName") == one.get("baseRefName")
}

/// 解析 `gh pr list --json …` 的輸出，取第一筆這個分支的
pub fn parse(json: &str) -> Option<MergeRequest> {
    let listed: Value = serde_json::from_str(json).ok()?;
    let first = listed.as_array()?.iter().find(|one| !namesake(one))?;
    let state = state(first)?;
    Some(MergeRequest {
        forge: Forge::GitHub,
        number: first.get("number")?.as_u64()?,
        state,
        url: first.get("url").and_then(Value::as_str).unwrap_or_default().to_owned(),
        base: first.get("baseRefName").and_then(Value::as_str).unwrap_or_default().to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::MrState;

    #[test]
    fn reads_the_first_pull_request() {
        let draft = r#"[{"number":7,"state":"OPEN","isDraft":true,"url":"https://github.com/o/r/pull/7"}]"#;
        let found = parse(draft).unwrap();
        assert_eq!((found.number, found.state), (7, MrState::Draft));
        for (state, expected) in [("OPEN", MrState::Open), ("MERGED", MrState::Merged), ("CLOSED", MrState::Closed)] {
            let json = format!(r#"[{{"number":1,"state":"{state}","isDraft":false,"url":""}}]"#);
            assert_eq!(parse(&json).unwrap().state, expected, "{state}");
        }
        let fork = r#"{"number":3,"state":"OPEN","isCrossRepository":true,"headRefName":"main","baseRefName":"main"}"#;
        assert_eq!(parse(&format!("[{fork}]")), None);
        assert_eq!(
            parse(&fork.replace("main\"}", "stable\"}").replacen('{', "[{", 1).replace('}', "}]")).unwrap().number,
            3
        );
        assert_eq!(parse("[]"), None);
        assert_eq!(parse("not json"), None);
    }
}
