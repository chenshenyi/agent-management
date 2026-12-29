//! commit 歷史與單一 commit 的內容。

use std::path::{Path, PathBuf};

use super::changes::{checked, run};
use am_core::problem::Outcome;

/// 欄位以 0x1f、筆與筆以 0x1e 分隔：hash、短 hash、作者、時間（Unix 秒）、refs、標題
const LOG_FORMAT: &str = "--format=%H%x1f%h%x1f%an%x1f%at%x1f%D%x1f%s%x1f%B%x1e";

/// 線圖要的欄位：hash、短 hash、作者、時間（Unix 秒）、父節點、分支、標題；分隔同上
const GRAPH_FORMAT: &str = "--format=%H%x1f%h%x1f%an%x1f%at%x1f%P%x1f%D%x1f%s%x1e";

/// 一個 worktree 停在哪裡
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub path: PathBuf,
    pub head: String,
    /// detached HEAD 時是空的
    pub branch: String,
    /// 是不是 `top` 自己
    pub here: bool,
}

/// `git worktree list --porcelain`，第一筆是主要的 checkout。還沒有 commit 的（HEAD 全是 0）與 bare 的不列。
/// submodule 的主要 checkout 列出來的是 `.git/modules/…`，不是工作目錄，所以它是不是 `top` 由 `primary` 決定，不比路徑
fn parse_checkouts(porcelain: &str, top: &Path, primary: bool) -> Vec<Checkout> {
    porcelain
        .split("\n\n")
        .enumerate()
        .filter_map(|(index, block)| {
            let value = |name| block.lines().find_map(|line| line.strip_prefix(name));
            let listed = Path::new(value("worktree ")?);
            let here = if index == 0 { primary } else { !primary && listed == top };
            let head = value("HEAD ").filter(|head| head.chars().any(|one| one != '0'))?;
            Some(Checkout {
                path: if here { top } else { listed }.to_path_buf(),
                head: head.to_owned(),
                branch: value("branch refs/heads/").unwrap_or_default().to_owned(),
                here,
            })
        })
        .collect()
}

/// repo 的每個 worktree；資料夾已經不在的不列
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn checkouts(top: &Path) -> Outcome<Vec<Checkout>> {
    let places = run(top, &["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"], &[], None)?;
    let places = checked(&places, "git rev-parse ")?;
    let mut places = places.lines();
    let primary = places.next() == places.next();
    let output = run(top, &["worktree", "list", "--porcelain"], &[], None)?;
    let mut found = parse_checkouts(&checked(&output, "git worktree list ")?, top, primary);
    found.retain(|one| one.path.is_dir());
    Ok(found)
}

/// 本機與 remote 的全部分支，加上 `heads`（detached 的 worktree 不在任何分支上）最近的 `limit` 筆。
/// 不用 `--all`：快照與收起來的改動也有 ref。`heads` 裡找不到的 commit 略過。
/// 不要求 git 排好父子順序：那要先走完整段歷史（30 萬個 commit 約 0.9 秒），分頁開著時每幾秒讀一次
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn log_branches(top: &Path, heads: &[&str], limit: usize) -> Outcome<String> {
    let count = format!("--max-count={limit}");
    let mut args = vec![
        "log",
        "--no-show-signature",
        "--ignore-missing",
        "--decorate=full",
        "--decorate-refs=refs/heads",
        "--decorate-refs=refs/remotes",
        GRAPH_FORMAT,
        &count,
        "--branches",
        "--remotes",
    ];
    args.extend(heads);
    args.push("--");
    checked(&run(top, &args, &[], None)?, "git log ")
}

/// `head` 自己最近的 `limit` 筆：別的分支太新、它排不進上面那一份時補上
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn log_head(top: &Path, head: &str, limit: usize) -> Outcome<String> {
    let count = format!("--max-count={limit}");
    let args = [
        "log",
        "--no-show-signature",
        "--decorate=full",
        "--decorate-refs=refs/heads",
        "--decorate-refs=refs/remotes",
        GRAPH_FORMAT,
        &count,
        head,
        "--",
    ];
    checked(&run(top, &args, &[], None)?, "git log ")
}

fn has_commits(top: &Path) -> Outcome<bool> {
    Ok(run(top, &["rev-parse", "--verify", "--quiet", "HEAD"], &[], None)?.status.success())
}

/// 最近的 `limit` 筆；還沒有 commit 時是空字串
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn log(top: &Path, limit: usize) -> Outcome<String> {
    if !has_commits(top)? {
        return Ok(String::new());
    }
    let count = format!("--max-count={limit}");
    checked(&run(top, &["log", "--no-show-signature", LOG_FORMAT, &count], &[], None)?, "git log ")
}

/// 動到 `path` 的最近 `limit` 筆（格式同 [`log`]），不跨改名（不管使用者的 `log.follow`）；沒有 commit 時是空字串
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn log_of(top: &Path, path: &str, limit: usize) -> Outcome<String> {
    if !has_commits(top)? {
        return Ok(String::new());
    }
    let count = format!("--max-count={limit}");
    checked(&run(top, &["log", "--no-follow", LOG_FORMAT, &count, "--"], &[path.to_owned()], None)?, "git log ")
}

/// 工作目錄裡的 `path` 每一行最後是哪個 commit 改的（`blame --porcelain`）；還沒 commit 的行 hash 全是 0
///
/// # Errors
///
/// git 執行不了或回報失敗（例如檔案還沒進 git）。
pub fn blame(top: &Path, path: &str) -> Outcome<String> {
    // 不做 textconv；clean filter 關不掉，行數可能跟磁碟上的檔案不同
    let args = ["blame", "--porcelain", "--no-textconv", "--"];
    checked(&run(top, &args, &[path.to_owned()], None)?, "git blame ")
}

/// `path` 是不是 git 在追蹤的檔案（含只暫存、還沒 commit 的）
///
/// # Errors
///
/// git 執行不了。
pub fn tracked(top: &Path, path: &str) -> Outcome<bool> {
    let args = ["ls-files", "--error-unmatch", "--"];
    Ok(run(top, &args, &[path.to_owned()], None)?.status.success())
}

/// 訊息與作者。`hash` 由呼叫的一方確認是十六進位
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn message(top: &Path, hash: &str) -> Outcome<String> {
    let format = "--format=%H%x1f%an%x1f%ae%x1f%ad%x1f%B";
    checked(
        &run(top, &["show", "--no-show-signature", "--no-patch", "--date=iso", format, hash], &[], None)?,
        "git show ",
    )
}

/// 這個 commit 改了什麼；merge 跟第一個父節點比
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn patch(top: &Path, hash: &str) -> Outcome<String> {
    let args = [
        "show",
        "--no-show-signature",
        "--format=",
        "--no-color",
        "--no-ext-diff",
        "-M",
        "--diff-merges=first-parent",
        hash,
    ];
    checked(&run(top, &args, &[], None)?, "git show ")
}

/// 這個 commit 動到哪些檔案（`--name-status`）；merge 跟第一個父節點比
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn files(top: &Path, hash: &str) -> Outcome<String> {
    let args = [
        "show",
        "--no-show-signature",
        "--format=",
        "--name-status",
        "--no-color",
        "-M",
        "--diff-merges=first-parent",
        hash,
    ];
    checked(&run(top, &args, &[], None)?, "git show ")
}

/// 這個 commit 裡單一檔案的改動。路徑照字面比對（不展開 `*` 之類）；改名要連舊路徑一起給
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn patch_of(top: &Path, hash: &str, paths: &[String]) -> Outcome<String> {
    let args = [
        "show",
        "--no-show-signature",
        "--format=",
        "--no-color",
        "--no-ext-diff",
        "-M",
        "--diff-merges=first-parent",
        hash,
        "--",
    ];
    checked(&run(top, &args, paths, None)?, "git show ")
}

/// 標題清單，給產生訊息時參考寫法
#[must_use]
pub fn subjects(top: &Path, limit: usize) -> String {
    if !has_commits(top).unwrap_or(false) {
        return String::new();
    }
    let count = format!("--max-count={limit}");
    let output = run(top, &["log", "--format=%s", &count], &[], None);
    output.and_then(|output| checked(&output, "git log ")).unwrap_or_default()
}
