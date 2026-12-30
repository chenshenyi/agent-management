//! 對 commit 連回對話用的幾個讀取：HEAD 的 reflog、作者時間與改動的 patch-id。

use std::path::Path;
use std::process::Stdio;

use am_core::paths;

/// reflog 往回看幾筆
const DEPTH: &str = "1000";

fn output(directory: &Path, args: &[&str]) -> Option<String> {
    let mut command = paths::command("git");
    command.arg("--no-optional-locks").arg("-C").arg(directory).args(args);
    let found = command.output().ok().filter(|one| one.status.success())?;
    Some(String::from_utf8_lossy(&found.stdout).trim_end().to_owned())
}

/// 這個 worktree 的 HEAD 去過的 commit 與原因，新的在前；讀不到或還沒有 commit 是空的
#[must_use]
pub fn head_log(worktree: &Path) -> Vec<(String, String)> {
    let found =
        output(worktree, &["log", "-g", "--no-show-signature", "--format=%H%x09%gs", "-n", DEPTH, "HEAD", "--"]);
    let lines = found.unwrap_or_default();
    lines
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(hash, why)| (hash.to_owned(), why.to_owned()))
        .collect()
}

/// `name` 指的 commit 的完整 hash 與作者時間（Unix 秒）
#[must_use]
pub fn authored(repository: &Path, name: &str) -> Option<(String, i64)> {
    let commit = format!("{name}^{{commit}}");
    let args = ["show", "-s", "--no-show-signature", "--format=%H%x09%at", "--end-of-options", &commit];
    let found = output(repository, &args)?;
    let (hash, at) = found.split_once('\t')?;
    Some((hash.to_owned(), at.parse().ok()?))
}

/// 改動內容的指紋：rebase 之後不變。合併與空的 commit 沒有
#[must_use]
pub fn patch_id(repository: &Path, commit: &str) -> Option<String> {
    let mut diff = paths::command("git");
    diff.arg("-C").arg(repository);
    diff.args(["diff-tree", "-p", "--root", "--no-renames", "--no-ext-diff", "--no-textconv", commit, "--"]);
    let mut diff = diff.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut identify = paths::command("git");
    identify.arg("-C").arg(repository).args(["patch-id", "--stable"]).stdin(Stdio::from(diff.stdout.take()?));
    let found = identify.output().ok().filter(|one| one.status.success());
    // 一定要收掉，不然留下僵屍行程
    let read = diff.wait().is_ok_and(|status| status.success());
    let found = found.filter(|_| read)?;
    String::from_utf8_lossy(&found.stdout).split_whitespace().next().map(str::to_owned)
}
