//! 父分支前進（或被改寫）之後，把目前分支自己的 commit 用 `rebase --onto` 接到它最新的位置。
//! [`plan`] 只讀不改；[`rebase`] 做不成就回到原本的樣子。

use std::collections::BTreeSet;
use std::path::Path;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

use crate::changes::{branch, checked, run};
use crate::restore::occupied;
use crate::sync::{Halted, halted, pushed};
use crate::{commit_of, git, snapshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub subject: String,
}

/// 逐個接的時候第一個接不上的
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clash {
    pub commit: Commit,
    pub files: Vec<String>,
}

/// 依序模擬每一個 commit 的結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forecast {
    Clean,
    Conflicts(Clash),
    /// git 太舊，沒有 `merge-tree --merge-base`
    Unknown,
}

/// 要怎麼接
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// 父分支現在的 commit
    pub onto: String,
    /// 這個分支自己的 commit 從哪裡之後開始
    pub fork: String,
    /// 父分支有幾個 commit 是這裡沒有的
    pub behind: u32,
    /// 要重新接的，舊的在前
    pub replay: Vec<Commit>,
    /// 父分支以前有、現在沒有的 commit（它被改寫過）：不重播
    pub left_out: Vec<Commit>,
    /// 自己的 commit 裡有合併，rebase 會攤平
    pub merges: bool,
    /// 父分支新增的路徑被忽略的檔案占著，git 會直接蓋掉
    pub overwritten: Option<String>,
    /// 接完之後要強制推送才推得上去
    pub published: bool,
}

fn count(top: &Path, range: &str) -> Outcome<u32> {
    Ok(git(top, &["rev-list", "--count", range, "--"])?.parse().unwrap_or_default())
}

/// `parent` 有幾個 commit 是目前的 `HEAD` 沒有的
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn behind(top: &Path, parent: &str) -> Outcome<u32> {
    count(top, &format!("HEAD..{parent}"))
}

fn ancestor(top: &Path, earlier: &str, later: &str) -> bool {
    git(top, &["merge-base", "--is-ancestor", earlier, later]).is_ok()
}

fn commits(top: &Path, selection: &[&str]) -> Outcome<Vec<Commit>> {
    let format = ["log", "--no-show-signature", "--reverse", "--topo-order", "--format=%H%x1f%h%x1f%s"];
    let listed = git(top, &[&format[..], selection, &["--"]].concat())?;
    let commit = |line: &str| {
        let mut fields = line.splitn(3, '\u{1f}');
        let (hash, short) = (fields.next()?.to_owned(), fields.next()?.to_owned());
        Some(Commit { hash, short, subject: fields.next().unwrap_or_default().to_owned() })
    };
    Ok(listed.lines().filter_map(commit).collect())
}

/// 在這個分支上做出來的 commit（從它的 reflog 看）。只是移過去的（建立、reset、快轉）不算
fn made_here(top: &Path, name: &str) -> BTreeSet<String> {
    let reference = format!("refs/heads/{name}");
    let listed = git(top, &["log", "-g", "--no-show-signature", "--format=%H%x1f%gs", &reference, "--"]);
    let made = |line: &str| {
        let (hash, what) = line.split_once('\u{1f}')?;
        let written = ["commit", "cherry-pick", "revert", "am:"].iter().any(|start| what.starts_with(start));
        let merged = what.contains("Merge made by");
        // 沒有自己的 commit 時，rebase 完停在父分支的 commit 上（訊息結尾是那個 commit）
        let rebased = what.contains("(finish)") && !what.ends_with(hash);
        (written || merged || rebased).then(|| hash.to_owned())
    };
    listed.unwrap_or_default().lines().filter_map(made).collect()
}

/// 分岔點。父分支被改寫過時，一般的 merge-base 太舊，會把父分支舊的 commit 也當成自己的，
/// 所以先看父分支的 reflog（`--fork-point`）。但父分支曾經含有、後來拿掉的也可能是在這裡做的 commit
/// （併進去又 reset），那種照 merge-base，寧可多接也不丟
fn fork_point(top: &Path, parent: &str, name: &str) -> Outcome<(String, String)> {
    let base = git(top, &["merge-base", parent, "HEAD"])
        .map_err(|_none| Problem::Refused(tr("The two branches have no commit in common").to_owned()))?;
    let Ok(point) = git(top, &["merge-base", "--fork-point", parent, "HEAD"]) else {
        return Ok((base.clone(), base));
    };
    if point == base || !ancestor(top, &base, &point) {
        return Ok((base.clone(), base));
    }
    let skipped = commits(top, &[&format!("{base}..{point}")])?;
    let own = made_here(top, name);
    let fork = if skipped.iter().any(|one| own.contains(&one.hash)) { base.clone() } else { point };
    Ok((base, fork))
}

fn nul(text: &str) -> impl Iterator<Item = &str> {
    text.split('\0').map(|one| one.trim_start_matches('\n')).filter(|one| !one.is_empty())
}

/// 接上去的過程會寫出來、現在不在版本控制裡、而位置上已經有東西的第一個路徑
fn overwritten(top: &Path, onto: &str, fork: &str) -> Outcome<Option<String>> {
    let common = ["--no-renames", "--diff-filter=A", "--name-only", "-z"];
    let parent = git(top, &[&["diff"][..], &common, &["HEAD", onto, "--"]].concat())?;
    let range = format!("{fork}..HEAD");
    let own = git(top, &[&["log", "--no-show-signature", "--format="][..], &common, &[&range, "--"]].concat())?;
    let tracked = git(top, &["ls-tree", "-r", "-z", "--name-only", "--full-tree", "HEAD"])?;
    let tracked: BTreeSet<&str> = nul(&tracked).collect();
    let found = nul(&parent).chain(nul(&own)).find(|path| !tracked.contains(path) && occupied(top, path));
    Ok(found.map(str::to_owned))
}

/// 照 rebase 的做法一個一個接，只寫出沒有 ref 指著的物件
fn simulate(top: &Path, onto: &str, replay: &[Commit]) -> Outcome<Forecast> {
    let mut tip = onto.to_owned();
    for commit in replay {
        let base = format!("--merge-base={}^", commit.hash);
        let options = ["merge-tree", "--write-tree", "--name-only", "--no-messages", "-z"];
        let args = [&options[..], &[&base, &tip, &commit.hash]].concat();
        let output = run(top, &args, &[], None)?;
        let printed = String::from_utf8_lossy(&output.stdout);
        let mut fields = printed.split_terminator('\0');
        match (output.status.code(), fields.next()) {
            (Some(0), Some(tree)) => tip = snapshot::synthesize(top, &tip, tree, 0, "restack")?,
            (Some(1), Some(_)) => {
                let files = fields.map(str::to_owned).collect();
                return Ok(Forecast::Conflicts(Clash { commit: commit.clone(), files }));
            }
            _ => return Ok(Forecast::Unknown),
        }
    }
    Ok(Forecast::Clean)
}

/// `parent` 是父分支的完整 ref 或名稱。什麼都不改
///
/// # Errors
///
/// 沒有共同的起點（`Refused`），或 git 失敗。
pub fn plan(top: &Path, parent: &str) -> Outcome<Plan> {
    let missing = || Problem::Refused(trf!("There is no commit {commit}", commit = parent));
    let onto = commit_of(top, parent).ok_or_else(missing)?;
    let name = branch(top);
    let (base, fork) = fork_point(top, parent, &name)?;
    let own = format!("{fork}..HEAD");
    let replay = commits(top, &["--no-merges", &own])?;
    let merges = count(top, &own)? > u32::try_from(replay.len()).unwrap_or(u32::MAX);
    let not_base = format!("^{base}");
    let both = format!("{onto}...{fork}");
    let left_out = commits(top, &["--cherry-pick", "--right-only", "--no-merges", &both, &not_base])?;
    // remote 上的同名分支含有接完之後不會再有的東西，或自己的 commit 已經用別的名稱推過
    let remote = pushed(top, &name).is_some_and(|tip| !ancestor(top, &tip, &onto));
    let elsewhere = replay.first().is_some_and(|first| {
        let contains = format!("--contains={}", first.hash);
        git(top, &["for-each-ref", "--count=1", "--format=%(refname)", &contains, "refs/remotes"])
            .is_ok_and(|found| !found.is_empty())
    });
    Ok(Plan {
        behind: behind(top, &onto)?,
        overwritten: overwritten(top, &onto, &fork)?,
        published: remote || elsewhere,
        onto,
        fork,
        replay,
        left_out,
        merges,
    })
}

/// 接上去會不會衝突
///
/// # Errors
///
/// git 執行不了。
pub fn forecast(top: &Path, plan: &Plan) -> Outcome<Forecast> {
    simulate(top, &plan.onto, &plan.replay)
}

/// 把 `fork` 之後的 commit 接到 `onto`。停在衝突或做不成時放棄，回到開始之前。
/// 呼叫前要確認沒有停在一半的操作、工作目錄是乾淨的
///
/// # Errors
///
/// 衝突（已經復原）、git 拒絕（例：`pre-rebase` hook），或復原失敗。
pub fn rebase(top: &Path, onto: &str, fork: &str) -> Outcome {
    let head = commit_of(top, "HEAD");
    // 使用者的設定可能會自動 stash、移動別的分支或改變接法
    let settings = [
        "core.editor=true",
        "rebase.autoStash=false",
        "rebase.updateRefs=false",
        "rebase.autoSquash=false",
        "rebase.rebaseMerges=false",
    ];
    let mut args: Vec<&str> = settings.iter().flat_map(|one| ["-c", *one]).collect();
    args.extend(["rebase", "--no-autostash", "--onto", onto, fork]);
    let output = run(top, &args, &[], None)?;
    if halted(top) == Some(Halted::Rebase) {
        let stopped = checked(&output, "git rebase ").err().map_or_default(|problem| problem.to_string());
        git(top, &["rebase", "--abort"])?;
        return Err(Problem::Refused(trf!(
            "The rebase stopped, so it was aborted and everything is as it was before: {detail}",
            detail = stopped
        )));
    }
    // 接好之後的 hook 失敗時結束碼也不是 0，但分支已經換好了
    if !output.status.success() && commit_of(top, "HEAD") == head {
        checked(&output, "git rebase ")?;
    }
    Ok(())
}
