//! commit 歷史與單一 commit 的內容。

use std::path::Path;

use super::changes::{checked, run};
use am_core::problem::Outcome;

/// 欄位以 0x1f、筆與筆以 0x1e 分隔：hash、短 hash、作者、相對時間、refs、標題
const LOG_FORMAT: &str = "--format=%H%x1f%h%x1f%an%x1f%ar%x1f%D%x1f%s%x1f%B%x1e";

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
    checked(&run(top, &["log", LOG_FORMAT, &count], &[], None)?, "git log ")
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
    checked(&run(top, &["show", "--no-patch", "--date=iso", format, hash], &[], None)?, "git show ")
}

/// 這個 commit 改了什麼；merge 跟第一個父節點比
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn patch(top: &Path, hash: &str) -> Outcome<String> {
    let args = ["show", "--format=", "--no-color", "--no-ext-diff", "-M", "--diff-merges=first-parent", hash];
    checked(&run(top, &args, &[], None)?, "git show ")
}

/// 這個 commit 動到哪些檔案（`--name-status`）；merge 跟第一個父節點比
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn files(top: &Path, hash: &str) -> Outcome<String> {
    let args = ["show", "--format=", "--name-status", "--no-color", "-M", "--diff-merges=first-parent", hash];
    checked(&run(top, &args, &[], None)?, "git show ")
}

/// 這個 commit 裡單一檔案的改動。路徑照字面比對（不展開 `*` 之類）；改名要連舊路徑一起給
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn patch_of(top: &Path, hash: &str, paths: &[String]) -> Outcome<String> {
    let args = ["show", "--format=", "--no-color", "--no-ext-diff", "-M", "--diff-merges=first-parent", hash, "--"];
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
