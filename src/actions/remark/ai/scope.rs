//! AI review 看哪些改動，以及它說的行在檔案的哪裡。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::super::{Origin, numbered, root};
use super::prompt::Finding;
use crate::actions::inspect::{self, Target};
use crate::actions::remote;
use crate::model::remark::Place;
use crate::model::review::Version;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::git::changes::{Change, Status};
use am_git::{changes, request, sync};

/// 改動最多給多少（位元組，約十萬個 token）；放不下的檔案整個不給，並且說出來
const LIMIT: usize = 300_000;
/// 一則意見最多標幾行
const SPAN: usize = 20;

/// 本機有沒有東西可看；只看狀態，不讀內容
pub fn check(target: &Target, top: &Path) -> Outcome {
    let found = inspect::status(target)?;
    if found.changes.is_empty() && remote::base(top, &found.branch).is_none() {
        return Err(nothing());
    }
    Ok(())
}

fn nothing() -> Problem {
    Problem::Refused(tr("There are no changes to review").to_owned())
}

/// 要看的改動
#[derive(Debug, Default)]
pub struct Scope {
    /// 看的是什麼：還沒 commit 的，或從哪個分支以來的
    pub about: String,
    pub patch: String,
    /// 檔案 → 改動之後的內容，開始時就取好：review 要幾分鐘，這段時間 agent 可能又改了
    pub files: BTreeMap<String, String>,
    /// 太大或讀不了、沒給 AI 看的檔案
    pub skipped: Vec<String>,
    /// 其他要讓使用者知道的
    pub notes: Vec<String>,
}

/// 把整份 diff 照檔案分開；檔案內容的行前面一定有一個字元，不會被當成開頭
fn split(patch: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            let name = line.trim_end().rsplit_once(" b/").map_or("", |(_, name)| name);
            found.push((name.to_owned(), String::new()));
        }
        if let Some((_, text)) = found.last_mut() {
            text.push_str(line);
        }
    }
    found
}

impl Scope {
    /// 小的先放：一個很大的產生檔不會擠掉其他的
    fn new(about: String, pieces: Vec<(String, String)>, limit: usize, read: impl Fn(&str) -> Option<String>) -> Self {
        let mut order: Vec<(usize, usize)> = pieces.iter().map(|(_, text)| text.len()).enumerate().collect();
        order.sort_by_key(|(_, size)| *size);
        let mut left = limit;
        let mut kept = vec![false; pieces.len()];
        for (index, size) in order {
            if let Some(rest) = left.checked_sub(size)
                && let Some(slot) = kept.get_mut(index)
            {
                left = rest;
                *slot = true;
            }
        }
        let mut scope = Self { about, ..Self::default() };
        for ((path, text), keep) in pieces.into_iter().zip(kept) {
            if keep {
                scope.patch.push_str(&text);
                if let Some(content) = read(&path) {
                    scope.files.insert(path, content);
                }
            } else {
                scope.skipped.push(path);
            }
        }
        scope
    }

    /// 還沒 commit 的全部改動；都 commit 了就是整個分支
    fn local(target: &Target, top: &Path) -> Outcome<Self> {
        let found = inspect::status(target)?;
        if found.changes.is_empty() {
            let (known, name) = remote::base(top, &found.branch).ok_or_else(nothing)?;
            return Self::since(top, &known, "HEAD", &name);
        }
        let mut pieces = split(&changes::uncommitted(top)?);
        let mut unread = Vec::new();
        let untracked = |one: &&Change| one.unstaged == Some(Status::Untracked);
        for change in found.changes.iter().filter(untracked) {
            let small = fs::metadata(top.join(&change.path))
                .is_ok_and(|one| usize::try_from(one.len()).is_ok_and(|size| size <= LIMIT));
            // 太大的不讀
            match small.then(|| changes::diff_untracked(top, &change.path)) {
                Some(Ok(text)) => pieces.push((change.path.clone(), text)),
                _ => unread.push(change.path.clone()),
            }
        }
        let read = |path: &str| fs::read_to_string(top.join(path)).ok();
        let mut scope = Self::new(tr("changes that are not committed").to_owned(), pieces, LIMIT, read);
        scope.skipped.extend(unread);
        Ok(scope)
    }

    fn since(top: &Path, base: &str, tip: &str, name: &str) -> Outcome<Self> {
        let (_, patch) = sync::since(top, base, tip)?;
        let about = trf!("changes since {name}", name);
        Ok(Self::new(about, split(&patch), LIMIT, |path| am_git::file_at(top, tip, path)))
    }

    /// MR 的改動：推上去的那一版，跟它要合併進的分支比。先更新本機記得的
    fn request(top: &Path, base: &str) -> Outcome<Self> {
        if !am_git::valid_name(top, base) {
            return Err(Problem::Refused(trf!("“{base}” is not a branch name", base)));
        }
        let branch = changes::branch(top);
        let known = !branch.is_empty() && sync::pushed(top, &branch).is_some();
        let wanted = if known { vec![base, &branch] } else { vec![base] };
        let fetched = sync::fetch(top, &wanted)
            .map_err(|problem| problem.to_string())
            .and_then(|command| am_forge::execute(command, None));
        let tip = Some(branch.as_str()).filter(|one| !one.is_empty()).and_then(|one| sync::pushed(top, one));
        let from = sync::pushed(top, base)
            .or_else(|| am_git::commit_of(top, &format!("refs/heads/{base}")))
            .ok_or_else(|| Problem::Refused(trf!("There is no branch {base} here", base)))?;
        let mut scope = Self::since(top, &from, tip.as_deref().unwrap_or("HEAD"), base)?;
        if let Err(reason) = fetched {
            scope.notes.push(trf!("Could not fetch first, so this may not be the latest version: {reason}", reason));
        }
        Ok(scope)
    }

    /// 打開著的 MR 抓下來的那一版；不連網，也不看工作目錄
    fn version(top: &Path, version: &Version) -> Outcome<Self> {
        if am_git::commit_of(top, &version.head).is_none() {
            return Err(Problem::Refused(
                tr("This version is not in this copy of the repo yet; refresh to fetch it").to_owned(),
            ));
        }
        let patch = request::patch(top, &version.start, &version.head, &[])?;
        let about = trf!("changes of MR {mr}", mr = version.reference());
        Ok(Self::new(about, split(&patch), LIMIT, |path| am_git::file_at(top, &version.head, path)))
    }

    /// 看 MR 就是它那一版；否則 `base` 是目前分支的 MR 要合併進的分支，沒給就看本機的改動
    pub fn collect(origin: &Origin, base: Option<&str>) -> Outcome<Self> {
        origin.target.repository()?;
        let top = root(&origin.target);
        let scope = match (&origin.version, base) {
            (Some(version), _) => Self::version(top, version),
            (None, Some(base)) => Self::request(top, base),
            (None, None) => Self::local(&origin.target, top),
        }?;
        if !scope.patch.is_empty() {
            return Ok(scope);
        }
        if scope.skipped.is_empty() {
            return Err(nothing());
        }
        Err(Problem::Refused(trf!("The changes are too large to review: {files}", files = scope.skipped.join(", "))))
    }

    /// 它說的那幾行，與確不確定；不在這次改動的檔案裡是 `None`。
    /// 行號常常差一點，所以以它抄的那一行為準，找最近的
    pub fn locate(&self, finding: &Finding) -> Option<(Place, bool)> {
        let path = finding.path.trim_start_matches("./");
        let (path, text) = self.files.get_key_value(path)?;
        let lines = numbered(text);
        let quoted = finding.code.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
        let nearest = |wanted: &str| {
            let same = lines.iter().filter(|(_, line)| !wanted.is_empty() && line.trim() == wanted);
            same.map(|(number, _)| *number).min_by_key(|number| number.abs_diff(finding.line))
        };
        // 有時連 diff 的 `+` 一起抄
        let exact = nearest(quoted).or_else(|| nearest(quoted.trim_start_matches('+').trim()));
        let first = exact.unwrap_or_else(|| finding.line.clamp(1, lines.len().max(1)));
        let more = finding.last.saturating_sub(finding.line).min(SPAN);
        let last = first.saturating_add(more).min(lines.len());
        Some((Place::take(&lines, path, false, (first, last))?, exact.is_some()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::prompt::{Finding, Severity};
    use super::{Scope, split};

    fn finding(path: &str, (line, last): (usize, usize), code: &str) -> Finding {
        let (path, code) = (path.to_owned(), code.to_owned());
        Finding { path, line, last, code, severity: Severity::Low, body: "b".to_owned() }
    }

    #[test]
    fn a_finding_lands_on_the_line_it_quotes() {
        let mut scope = Scope::default();
        scope.files.insert("a.rs".to_owned(), "one\n  two\nthree\nfour\n  two\n".to_owned());
        let at = |path: &str, range: (usize, usize), code: &str| {
            scope.locate(&finding(path, range, code)).map(|(place, sure)| (place.line, place.last(), sure))
        };
        for (path, range, code, expected) in [
            ("a.rs", (2, 2), "  two", Some((2, 2, true))),
            // 行號不對，照抄的那一行找最近的
            ("a.rs", (4, 4), "two", Some((5, 5, true))),
            ("./a.rs", (1, 2), "+three\n+four", Some((3, 4, true))),
            // 檔案裡沒有那一行：照它給的行號，但不確定
            ("a.rs", (90, 95), "nowhere", Some((5, 5, false))),
            ("a.rs", (0, 0), "", Some((1, 1, false))),
            ("other.rs", (1, 1), "one", None),
            ("../a.rs", (1, 1), "one", None),
        ] {
            assert_eq!(at(path, range, code), expected, "{path} {range:?} {code}");
        }
    }

    #[test]
    fn files_that_do_not_fit_are_named() {
        let piece = |name: &str, size: usize| format!("diff --git a/{name} b/{name}\n+{}\n", "x".repeat(size));
        let patch = [piece("big b/lock", 500), piece("a.rs", 10), piece("b.rs", 10)].concat();
        let pieces = split(&patch);
        assert_eq!(pieces.iter().map(|(_, text)| text.as_str()).collect::<String>(), patch);
        let scope = Scope::new(String::new(), pieces, 200, |path| Some(path.to_owned()));
        assert_eq!(scope.skipped, ["lock"]);
        assert_eq!(scope.files.keys().collect::<Vec<_>>(), ["a.rs", "b.rs"]);
        assert!(scope.patch.contains("b/a.rs") && !scope.patch.contains("lock"));
    }
}
