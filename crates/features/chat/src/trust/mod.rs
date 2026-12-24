//! Claude Code 是否已經信任某個資料夾。`--print` 不會問，所以沒信任過的先問使用者，或改在終端機開。

mod edit;
mod runs;

use std::path::Path;

use serde_json::Value;

pub use edit::accept;
pub use runs::{servers, settings};

/// 每個專案的紀錄裡，記著使用者信任過的那個欄位
const FIELD: &str = "hasTrustDialogAccepted";

/// `state` 是 `.claude.json` 的內容；`toplevel`、`main` 是 git repo 的根目錄與主要 checkout（不在 repo 裡時是 `None`）。
///
/// git repo 只看自己到根目錄與主要 checkout，不繼承 repo 外面的信任；一般資料夾繼承任何上層。
/// 讀不出紀錄格式時當作已信任（照常無頭執行）
pub fn is_trusted(state: &Value, directory: &Path, toplevel: Option<&Path>, main: Option<&Path>) -> bool {
    let Some(projects) = state.get("projects").and_then(Value::as_object) else {
        return true;
    };
    let accepted = |path: &Path| {
        path.to_str().and_then(|key| projects.get(key)).and_then(|project| project.get(FIELD)).and_then(Value::as_bool)
            == Some(true)
    };
    let mut ancestors = directory.ancestors();
    let within = match toplevel {
        Some(toplevel) => ancestors.take_while(|path| path.starts_with(toplevel)).any(accepted),
        None => ancestors.any(accepted),
    };
    within || main.is_some_and(accepted)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::is_trusted;

    #[test]
    fn matches_observed_behaviour() {
        let state = json!({ "projects": {
            "/code": { "hasTrustDialogAccepted": true },
            "/code/learning": { "hasTrustDialogAccepted": true },
            "/code/untouched": { "hasTrustDialogAccepted": false },
        }});
        // (資料夾, repo 根目錄, 主要 checkout, 是否信任)
        let cases = [
            ("/code/learning", Some("/code/learning"), Some("/code/learning"), true),
            ("/code/learning/sub", Some("/code/learning"), Some("/code/learning"), true),
            ("/elsewhere/tree", Some("/elsewhere/tree"), Some("/code/learning"), true),
            ("/code/nested", Some("/code/nested"), Some("/code/nested"), false),
            ("/code/group", None, None, true),
            ("/elsewhere/plain", None, None, false),
        ];
        for (directory, toplevel, main, expected) in cases {
            let trusted = is_trusted(&state, Path::new(directory), toplevel.map(Path::new), main.map(Path::new));
            assert_eq!(trusted, expected, "{directory}");
        }
        assert!(is_trusted(&json!({}), Path::new("/x"), None, None));
    }
}
