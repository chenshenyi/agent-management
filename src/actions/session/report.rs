//! 點選標記（除錯）的報告固定交給開發本程式的 session：側欄裡本程式 repo 的第一個 worktree（主要的 checkout）
//! 最上面那個 session。視窗的「送出」與命令列 `report` 共用。repo 照 `Cargo.toml` 的套件名稱認，不記本機路徑。

use std::fs;
use std::path::Path;

use super::{Launch, dispatch};
use crate::actions::{Context, worktree};
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

fn is_this_app(repository: &Path) -> bool {
    let name = format!("name = \"{}\"", env!("CARGO_PKG_NAME"));
    fs::read_to_string(repository.join("Cargo.toml")).is_ok_and(|text| text.lines().any(|line| line.trim() == name))
}

/// 報告要交給誰
pub fn target(context: &Context) -> Outcome<Session> {
    let snapshot = worktree::snapshot(context)?;
    let first = snapshot
        .worktrees
        .iter()
        .find(|(repository, _)| is_this_app(repository))
        .and_then(|(_, listed)| listed.first())
        .ok_or_else(|| Problem::Refused(tr("The sidebar does not have this app's repo; add it first").to_owned()))?;
    let directory = fs::canonicalize(&first.path).map_err(|error| Problem::io(tr("open"), &first.path, &error))?;
    // 清單是新的在前，跟側欄的順序一樣
    let found = context.store.list()?.into_iter().find(|one| one.directory == directory);
    found.ok_or_else(|| {
        Problem::Refused(trf!("{directory} has no session yet; start one first", directory = directory.display()))
    })
}

/// 交給那個 session（還在跑就排隊）
pub fn send(context: &Context, text: &str) -> Outcome<(Session, Launch)> {
    let session = target(context)?;
    let launch = dispatch(context, &session, text, &[])?;
    Ok((session, launch))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    use super::target;
    use crate::actions::{Context, session, worktree};

    #[test]
    fn goes_to_the_newest_session_in_this_apps_main_checkout() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let workspace = root.path().join("code");
        let repository = workspace.join("app");
        fs::create_dir_all(&repository).unwrap();
        let status = Command::new("git").args(["init", "-q"]).current_dir(&repository).status().unwrap();
        assert!(status.success());
        worktree::add_root(&context, &workspace).unwrap();
        // 不是本程式的 repo 不算
        assert!(target(&context).is_err());
        fs::write(repository.join("Cargo.toml"), "[package]\nname = \"agent-management\"\n").unwrap();
        assert!(target(&context).is_err(), "還沒有 session");
        let made = session::create(&context, &repository, "t", "").unwrap();
        assert_eq!(target(&context).unwrap().id, made.id);
    }
}
