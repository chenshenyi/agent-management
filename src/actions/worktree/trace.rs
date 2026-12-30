//! commit 連回「在哪個 session 的哪一問執行期間做的」。視窗與命令列共用。
//!
//! 背景執行一輪之後，只認同時符合兩件事的 commit：這一輪裡 worktree 的 HEAD reflog 新出現、是在這裡建立的；
//! 而且這一輪執行的 git 指令輸出裡印出了它。使用者自己 commit 的、終端機裡做的都不會出現在輸出裡。
//! 兩個 session 都認同一個 commit 時分不出來，之後都不顯示。格式見 `docs/formats.md`。

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::actions::Context;
use crate::actions::conversation;
use crate::model::session::Session;
use crate::model::session::store::OUTPUT;
use am_core::file;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_git::trace;

/// 這個功能的 extension
pub const PLUGIN: &str = "commit-trace";

/// 存在資料資料夾：移除 session、worktree 都不動它
const FILE: &str = "commits.json";
const LOCK: &str = "commits.lock";
/// 一輪開始前記下的東西，放在 session 的狀態資料夾
const MARK: &str = "trace.json";
const VERSION: u32 = 1;
/// 最多留幾筆
const KEPT: usize = 5000;
/// 指令輸出裡當成 hash 的最少字數
const SHORT: usize = 7;
/// 標籤裡的 session 名稱最多幾個字
const TITLE_CHARS: usize = 30;

#[derive(Debug, Serialize, Deserialize)]
struct Mark {
    worktree: PathBuf,
    /// 開始前 HEAD 去過的 commit
    before: Vec<String>,
    /// 開始時間（Unix 秒）
    started: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Link {
    commit: String,
    /// 改動的指紋；合併與空的 commit 沒有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    patch: Option<String>,
    /// 作者時間：rebase 不會改它
    authored: i64,
    /// `None`：不只一個 session 認它，分不出來
    session: Option<String>,
    /// 第幾問，從 1 起
    turn: usize,
    /// 記下的時間
    at: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Links {
    version: u32,
    links: Vec<Link>,
}

/// 一個 commit 是在哪裡做的
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub session: String,
    /// 第幾問，從 1 起
    pub turn: usize,
    /// session 的名稱；已經移除的是 `None`
    pub title: Option<String>,
    /// 這個 commit 是從當時那一個改寫來的（rebase、cherry-pick）
    pub rewritten: bool,
}

impl Made {
    /// 只說在哪一問的期間做的，不說是誰寫的
    pub fn label(&self) -> String {
        let turn = self.turn;
        let title = self.title.as_ref().map(|title| {
            let mut short: String = title.chars().take(TITLE_CHARS).collect();
            if short.len() < title.len() {
                short.push('…');
            }
            short
        });
        match (title, self.rewritten) {
            (Some(title), false) => trf!("Made during turn {turn} of “{title}”", turn, title),
            (Some(title), true) => trf!("Rewritten from a commit made during turn {turn} of “{title}”", turn, title),
            (None, false) => trf!("Made during turn {turn} of a removed session", turn),
            (None, true) => trf!("Rewritten from a commit made during turn {turn} of a removed session", turn),
        }
    }
}

fn mark_file(context: &Context, id: &str) -> PathBuf {
    context.store.state_directory(id).join(MARK)
}

fn links_file(context: &Context) -> PathBuf {
    context.local.data().join(FILE)
}

/// 背景執行一輪之前
pub fn begin(context: &Context, session: &Session) {
    let path = mark_file(context, &session.id);
    drop(fs::remove_file(&path));
    if !context.enabled(PLUGIN) {
        return;
    }
    let Some(worktree) = am_git::toplevel(&session.directory) else {
        return;
    };
    let before = trace::head_log(&worktree).into_iter().map(|(hash, _)| hash).collect();
    let mark = Mark { worktree, before, started: Timestamp::now().as_second() };
    // 記不下來就是這一輪不連結，不擋送出
    drop(file::write(&path, &mark));
}

/// 背景執行一輪結束（或被停掉）之後；沒有 [`begin`] 過的什麼都不做
pub fn settle(context: &Context, session: &Session) -> Outcome {
    let marked = mark_file(context, &session.id);
    let Some(mark) = file::read::<Mark>(&marked)? else {
        return Ok(());
    };
    drop(fs::remove_file(&marked));
    let output = fs::read_to_string(context.store.state_directory(&session.id).join(OUTPUT)).unwrap_or_default();
    let printed = printed(&output);
    if printed.is_empty() {
        return Ok(());
    }
    let before: HashSet<&String> = mark.before.iter().collect();
    let made: BTreeSet<String> = trace::head_log(&mark.worktree)
        .into_iter()
        .filter(|(hash, why)| created(why) && !before.contains(hash))
        .map(|(hash, _)| hash)
        .filter(|hash| printed.iter().any(|one| hash.starts_with(one)))
        .collect();
    if made.is_empty() {
        return Ok(());
    }
    // 最後一問要是這一輪送出的，編號才算得準
    let log = conversation::log(context, &session.id);
    let asked = log.turns().last().and_then(|turn| turn.at.parse::<Timestamp>().ok());
    if asked.is_none_or(|at| at.as_second() < mark.started) {
        return Ok(());
    }
    let turn = log.turns().len();
    let now = Timestamp::now().as_second();
    let new: Vec<Link> = made
        .into_iter()
        .filter_map(|hash| {
            let (commit, authored) = trace::authored(&mark.worktree, &hash)?;
            let patch = trace::patch_id(&mark.worktree, &commit);
            Some(Link { commit, patch, authored, session: Some(session.id.clone()), turn, at: now })
        })
        .collect();
    file::update(&links_file(context), &context.local.state().join(LOCK), |all: &mut Links| {
        add(&mut all.links, new);
        all.version = VERSION;
        Ok(())
    })
}

fn add(links: &mut Vec<Link>, new: Vec<Link>) {
    for one in new {
        match links.iter_mut().find(|known| known.commit == one.commit) {
            Some(known) if known.session != one.session || known.turn != one.turn => known.session = None,
            Some(_) => {}
            None => links.push(one),
        }
    }
    let extra = links.len().saturating_sub(KEPT);
    links.drain(..extra);
}

/// 測試用：直接記一筆
#[cfg(test)]
pub fn remember(context: &Context, repository: &Path, name: &str, session: &str, turn: usize) {
    let (commit, authored) = trace::authored(repository, name).unwrap();
    let patch = trace::patch_id(repository, &commit);
    let link = Link { commit, patch, authored, session: Some(session.to_owned()), turn, at: 0 };
    let kept = Links { version: VERSION, links: vec![link] };
    file::write(&links_file(context), &kept).unwrap();
}

/// reflog 的原因是不是在這裡建立了一個新的 commit；切換分支、快轉、拉取、rebase 都不是
fn created(why: &str) -> bool {
    let kind = why.split(':').next().unwrap_or_default();
    match kind.split_whitespace().next() {
        Some("commit" | "revert") => true,
        Some("cherry-pick") => !why.ends_with("fast-forward"),
        Some("merge") => why.contains("Merge made by"),
        _ => false,
    }
}

/// `stream-json` 輸出裡，會建立 commit 的 git 指令印出的像 hash 的字
fn printed(output: &str) -> BTreeSet<String> {
    let mut commands = HashSet::new();
    let mut found = BTreeSet::new();
    for line in output.lines().filter(|line| line.contains("\"tool_")) {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let blocks = event.pointer("/message/content").and_then(Value::as_array);
        for block in blocks.into_iter().flatten() {
            let field = |name: &str| block.get(name).and_then(Value::as_str).unwrap_or_default();
            match field("type") {
                "tool_use" => {
                    let command = block.pointer("/input/command").and_then(Value::as_str).unwrap_or_default();
                    let commits = ["commit", "merge", "cherry-pick", "revert"];
                    if command.contains("git") && commits.iter().any(|one| command.contains(one)) {
                        commands.insert(field("id").to_owned());
                    }
                }
                "tool_result" if commands.contains(field("tool_use_id")) => {
                    let text = match block.get("content") {
                        Some(Value::String(text)) => text.clone(),
                        Some(Value::Array(parts)) => {
                            parts.iter().filter_map(|one| one.get("text")?.as_str()).collect::<Vec<_>>().join("\n")
                        }
                        _ => String::new(),
                    };
                    let words = text.split(|one: char| !one.is_ascii_alphanumeric());
                    let hashes =
                        words.filter(|word| word.len() >= SHORT && word.bytes().all(|b| b.is_ascii_hexdigit()));
                    found.extend(hashes.map(str::to_owned));
                }
                _ => {}
            }
        }
    }
    found
}

/// 記下的連結裡，這個 commit 是哪一筆；改寫過的用作者時間加改動指紋接回，對到不只一個地方就不算
fn find(links: &[Link], repository: &Path, name: &str) -> Option<(Link, bool)> {
    let (commit, authored) = trace::authored(repository, name)?;
    if let Some(known) = links.iter().find(|one| one.commit == commit) {
        return Some((known.clone(), false));
    }
    let mut alike = links.iter().filter(|one| one.authored == authored && one.patch.is_some()).peekable();
    // 作者時間對得上才算指紋，大多數的 commit 到這裡就結束了
    alike.peek()?;
    let patch = trace::patch_id(repository, &commit)?;
    let mut same = alike.filter(|one| one.patch.as_ref() == Some(&patch));
    let first = same.next()?;
    same.all(|one| one.session == first.session && one.turn == first.turn).then(|| (first.clone(), true))
}

/// `name` 指的 commit 是在哪一問的期間做的；沒記下、分不出來、extension 移除了都是 `None`
pub fn lookup(context: &Context, repository: &Path, name: &str) -> Option<Made> {
    if !context.enabled(PLUGIN) {
        return None;
    }
    let all: Links = file::read(&links_file(context)).ok()??;
    if all.version != VERSION {
        return None;
    }
    let (link, rewritten) = find(&all.links, repository, name)?;
    let id = link.session?;
    let title = context.store.get(&id).ok().flatten().map(|session| session.title);
    let title = title.map(|one| if one.is_empty() { tr("Untitled").to_owned() } else { one });
    Some(Made { session: id, turn: link.turn, title, rewritten })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{KEPT, Link, add, created, printed};

    #[test]
    fn only_new_commits_count_as_made_here() {
        for why in ["commit: x", "commit (amend): x", "commit (merge): x", "cherry-pick: x", "revert: Revert x"] {
            assert!(created(why), "{why}");
        }
        assert!(created("merge topic: Merge made by the 'ort' strategy."));
        for why in [
            "checkout: moving from a to b",
            "reset: moving to HEAD~1",
            "merge topic: Fast-forward",
            "cherry-pick: fast-forward",
            "pull: Fast-forward",
            "rebase (pick): x",
            "clone: from x",
        ] {
            assert!(!created(why), "{why}");
        }
    }

    #[test]
    fn hashes_are_read_only_from_the_output_of_commands_that_commit() {
        let used = |id: &str, command: &str| {
            let block = json!({"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}});
            json!({"type": "assistant", "message": {"content": [block]}}).to_string()
        };
        let result = |id: &str, content: serde_json::Value| {
            let block = json!({"type": "tool_result", "tool_use_id": id, "content": content});
            json!({"type": "user", "message": {"content": [block]}}).to_string()
        };
        let lines = [
            used("a", "git add -A && git commit -m fix"),
            result("a", json!("[main 1a2b3c4] fix\n 1 file changed, 1234567 insertions")),
            used("b", "git log --oneline"),
            result("b", json!("deadbeef1 by hand")),
            used("c", "git -C x cherry-pick y"),
            result("c", json!([{"type": "text", "text": "[topic 9f8e7d6c5] y"}])),
            "not json \"tool_".to_owned(),
        ];
        let found: Vec<String> = printed(&lines.join("\n")).into_iter().collect();
        // 純數字的字也像 hash；之後要對得上 reflog 裡新的 commit 才算
        assert_eq!(found, ["1234567", "1a2b3c4", "9f8e7d6c5"]);
    }

    #[test]
    fn a_commit_two_places_claim_belongs_to_neither_and_the_file_stays_bounded() {
        let link = |commit: &str, session: &str, turn| Link {
            commit: commit.to_owned(),
            patch: None,
            authored: 0,
            session: Some(session.to_owned()),
            turn,
            at: 0,
        };
        let mut links = Vec::new();
        add(&mut links, vec![link("x", "a", 1), link("y", "a", 1)]);
        add(&mut links, vec![link("x", "a", 1), link("y", "b", 2)]);
        assert_eq!(links.iter().map(|one| one.session.as_deref()).collect::<Vec<_>>(), [Some("a"), None]);
        // 分不出來的之後也不能被認走
        add(&mut links, vec![link("y", "a", 1)]);
        assert_eq!(links[1].session, None);
        add(&mut links, (0..KEPT).map(|number| link(&number.to_string(), "a", 1)).collect());
        assert_eq!((links.len(), links[0].commit.as_str()), (KEPT, "0"));
    }
}
