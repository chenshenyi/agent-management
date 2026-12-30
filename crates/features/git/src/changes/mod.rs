//! 工作區的狀態、diff、暫存與 commit。
//!
//! 讀取一律帶 `--no-optional-locks`：畫面定時重讀狀態時不順手改 index，才不會跟 agent 的 git 指令搶 `index.lock`。

pub mod hunks;

use std::io::ErrorKind;
use std::path::Path;
use std::process::Output;

use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::process;
use am_core::trf;

pub(super) fn run(directory: &Path, args: &[&str], paths_after: &[String], input: Option<&str>) -> Outcome<Output> {
    let failed = |error| Problem::io(tr("run git in"), directory, &error);
    let mut command = paths::command("git");
    command.arg("-C").arg(directory).args(["--no-optional-locks", "-c", "core.quotepath=false"]);
    // 路徑照字面比對，檔名裡的 `*` 之類不當成 pattern；不帶路徑的命令不加（check-ignore 不接受）
    if !paths_after.is_empty() {
        command.arg("--literal-pathspecs");
    }
    command.args(args).args(paths_after);
    // 不限時間：commit 前的 hook 可能跑很久
    let found = process::run(&mut command, input.map(str::to_owned), None).map_err(failed)?;
    found.ok_or_else(|| failed(ErrorKind::TimedOut.into()))
}

pub(super) fn checked(output: &Output, what: &str) -> Outcome<String> {
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let detail = [&output.stderr, &output.stdout].map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned());
    Err(Problem::Fatal(trf!("{what} failed: {detail}", what, detail = detail.join("\n").trim())))
}

/// `status --porcelain=v2 -z` 的原始輸出
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn status(top: &Path) -> Outcome<String> {
    let args = ["status", "--porcelain=v2", "-z", "--untracked-files=all"];
    checked(&run(top, &args, &[], None)?, "git status ")
}

#[must_use]
pub fn branch(top: &Path) -> String {
    let output = run(top, &["branch", "--show-current"], &[], None);
    let name = output.and_then(|output| checked(&output, "git branch ")).unwrap_or_default();
    name.trim().to_owned()
}

/// `files` 裡被 `.gitignore` 忽略的那些
pub fn ignored(top: &Path, files: &[String]) -> Vec<String> {
    if files.is_empty() {
        return Vec::new();
    }
    let input = files.join("\0");
    // 沒有任何忽略的項目時結束碼是 1，不是失敗
    let Ok(output) = run(top, &["check-ignore", "-z", "--stdin"], &[], Some(&input)) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout).split('\0').filter(|one| !one.is_empty()).map(str::to_owned).collect()
}

/// 已暫存（`staged`）或未暫存的 diff。切段與暫存靠這份輸出的行號，影響它的使用者設定一律固定
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn diff(top: &Path, files: &[String], staged: bool) -> Outcome<Vec<u8>> {
    let mut args = vec!["-c", "diff.suppressBlankEmpty=false", "diff", "--no-color", "--no-ext-diff"];
    args.extend(["--no-textconv", "--submodule=short", "-M", "-U3", "--inter-hunk-context=0"]);
    args.extend(PREFIXES);
    if staged {
        args.push("--cached");
    }
    args.push("--");
    let output = run(top, &args, files, None)?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    checked(&output, "git diff ").map(String::into_bytes)
}

/// 不管使用者的 git 設定（`diff.noprefix`、`diff.mnemonicPrefix`），檔名前面固定是 `a/`、`b/`
pub(crate) const PREFIXES: [&str; 2] = ["--src-prefix=a/", "--dst-prefix=b/"];

/// 還沒 commit 的全部改動（暫存與沒暫存的一起，不含未追蹤的檔案）；一個 commit 都沒有時只有暫存的
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn uncommitted(top: &Path) -> Outcome<String> {
    let since = if crate::commit_of(top, "HEAD").is_some() { "HEAD" } else { "--cached" };
    let common = ["diff", "--no-color", "--no-ext-diff", "-M"];
    checked(&run(top, &[&common[..], &PREFIXES, &[since, "--"]].concat(), &[], None)?, "git diff ")
}

/// 未追蹤的檔案：跟空檔案比
///
/// # Errors
///
/// git 執行不了，或結束碼不是 0、1。
pub fn diff_untracked(top: &Path, file: &str) -> Outcome<String> {
    let args = ["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--no-index", "--", "/dev/null"];
    let output = run(top, &args, &[file.to_owned()], None)?;
    // `--no-index` 有差異時結束碼是 1
    match output.status.code() {
        Some(0 | 1) => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        _ => checked(&output, "git diff "),
    }
}

/// # Errors
///
/// git 執行不了或回報失敗。
pub fn stage(top: &Path, files: &[String]) -> Outcome {
    checked(&run(top, &["add", "-A", "--"], files, None)?, tr("Staging")).map(drop)
}

/// # Errors
///
/// git 執行不了或回報失敗。
pub fn unstage(top: &Path, files: &[String]) -> Outcome {
    // 還沒有任何 commit 時沒有 HEAD 可以還原
    let born = run(top, &["rev-parse", "--verify", "--quiet", "HEAD"], &[], None)?.status.success();
    let args: &[&str] = if born { &["restore", "--staged", "--"] } else { &["rm", "-r", "-q", "--cached", "--"] };
    checked(&run(top, args, files, None)?, tr("Unstaging")).map(drop)
}

/// 照使用者的 git 設定 commit（簽章、hooks 都照舊）
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn commit(top: &Path, message: &str) -> Outcome<String> {
    checked(&run(top, &["commit", "-F", "-"], &[], Some(message))?, "commit ")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::{ignored, stage, status};

    fn repository(root: &Path) {
        let done = Command::new("git").arg("-C").arg(root).args(["init", "-q"]).status().unwrap();
        assert!(done.success());
    }

    /// git 邊讀邊印：輸入與輸出都比管線的緩衝區大時，兩邊不能互等
    #[test]
    fn thousands_of_ignored_files_do_not_hang() {
        let directory = tempfile::tempdir().unwrap();
        repository(directory.path());
        fs::write(directory.path().join(".gitignore"), "*.log\n").unwrap();
        let files: Vec<String> = (0..6000).map(|number| format!("{number:0>48}.log")).collect();
        let (done, waiting) = mpsc::channel();
        let (root, asked) = (directory.path().to_path_buf(), files.clone());
        thread::spawn(move || done.send(ignored(&root, &asked)));
        assert_eq!(waiting.recv_timeout(Duration::from_secs(30)).unwrap(), files);
    }

    #[test]
    fn finds_ignored_entries_and_stages_names_literally() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        repository(root);
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("a*"), "").unwrap();
        fs::write(root.join("ab"), "").unwrap();

        assert_eq!(ignored(root, &["target".to_owned(), "ab".to_owned()]), ["target"]);
        stage(root, &["a*".to_owned()]).unwrap();
        let listed = status(root).unwrap();
        assert!(listed.contains("? ab"), "{listed:?}");
    }
}
