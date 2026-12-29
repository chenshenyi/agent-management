//! GitLab 的總覽：走 `glab api` 打 REST API（欄位固定，不隨 `glab` 的輸出格式變）。

use std::path::Path;
use std::thread;

use serde_json::Value;

use super::feedback::{Check, Comment, Note, joined};
use super::pending::{Reason, Unread, number as plain, settle};
use super::{Board, Current, Entry, Fact, LIMIT, REQUESTS, fact, text};
use crate::api::Site;
use crate::pull::gitlab::{Reviewer, discussions, reviewers};
use crate::pull::notes::{self, NOTE};
use crate::{Forge, MrState, gitlab, run};
use am_core::locale::tr;
use am_core::trf;

fn query(directory: &Path, endpoint: &str) -> Result<Value, String> {
    Site::here(directory, Forge::GitLab).get(endpoint).map_err(|problem| trf!("glab: {problem}", problem))
}

fn list(directory: &Path, endpoint: &str) -> Result<Vec<Value>, String> {
    let puzzled = || tr("Could not understand the answer of glab").to_owned();
    query(directory, endpoint)?.as_array().cloned().ok_or_else(puzzled)
}

fn number(value: &Value) -> u64 {
    value.get("iid").and_then(Value::as_u64).unwrap_or_default()
}

pub fn username(value: &Value) -> String {
    text(value, "username")
}

fn state(value: &Value) -> MrState {
    gitlab::state(value).unwrap_or_default()
}

fn request(value: &Value) -> Entry {
    let reference = format!("!{}", number(value));
    Entry { reference, title: text(value, "title"), url: text(value, "web_url"), ..Entry::default() }
}

/// 誰對一個 MR 表示過意見
#[derive(Debug, Default)]
struct Opinions {
    /// 有人核准或要求修改了
    reviewed: bool,
    /// 使用者自己 review 過了；GitLab 會一直把他留在 reviewer 裡
    done: bool,
    /// 有人要求修改、使用者自己的 MR 最近一次 pipeline 失敗：清單上的狀態只寫一個不能合併的原因，
    /// 專案沒規定的也不寫，不一定看得出來
    troubles: Vec<Reason>,
}

fn opinions(site: &Site<'_>, number: u64, account: &str, mine: bool) -> Opinions {
    let approvals = site.get(&format!("merge_requests/{number}/approvals")).unwrap_or_default();
    let approved = approvals.get("approved_by").and_then(Value::as_array).is_some_and(|all| !all.is_empty());
    let all = reviewers(site, &number.to_string());
    let whole = if mine { site.get(&format!("merge_requests/{number}")).unwrap_or_default() } else { Value::Null };
    let failed = whole.pointer("/head_pipeline/status").and_then(Value::as_str) == Some("failed");
    let blocked = all.iter().any(Reviewer::blocks);
    let troubles = [(blocked, Reason::ChangesRequested), (failed, Reason::ChecksFailed)];
    Opinions {
        troubles: troubles.into_iter().filter(|(found, _)| *found).map(|(_, reason)| reason).collect(),
        reviewed: approved || all.iter().any(Reviewer::decided),
        done: all.iter().any(|one| one.name == account && one.done()),
    }
}

fn author(value: &Value) -> String {
    value.get("author").map_or_default(username)
}

/// 開啟中清單的一列；`opinions` 沒問到（太多了）時只看清單上寫的
fn listed(value: &Value, opinions: Option<&Opinions>, account: &str) -> Entry {
    let state = state(value);
    let author = author(value);
    let mine = author == account;
    let status = text(value, "detailed_merge_status");
    let mut reviewers = value.get("reviewers").and_then(Value::as_array).into_iter().flatten().map(username);
    let requested = reviewers.any(|one| one == account) && !opinions.is_some_and(|one| one.done);
    let mut reasons = Vec::new();
    reasons.extend(requested.then_some(Reason::ReviewRequested));
    let trouble = |reason| opinions.is_some_and(|one| one.troubles.contains(&reason));
    let blocked = status == "requested_changes" || trouble(Reason::ChangesRequested);
    // `ci_must_pass` 也可能是還在跑，問得到 pipeline 就照它的
    let failed = opinions.map_or(status == "ci_must_pass", |_| trouble(Reason::ChecksFailed));
    reasons.extend((mine && blocked).then_some(Reason::ChangesRequested));
    reasons.extend((mine && failed).then_some(Reason::ChecksFailed));
    let reviewed = opinions.map_or(status != "not_approved", |one| one.reviewed) || blocked;
    reasons.extend((state == MrState::Open && !requested && !reviewed).then_some(Reason::WaitingForReview));
    Entry { reasons, ..request(value).listed(state, author) }
}

fn issue(value: &Value) -> Entry {
    let assignees = value.get("assignees").and_then(Value::as_array);
    let note = assignees.into_iter().flatten().map(username).collect::<Vec<_>>().join(tr(", "));
    Entry { reference: format!("#{}", number(value)), note, ..request(value) }
}

/// pipeline 的狀態
fn pipeline(value: &Value) -> Option<Fact> {
    let found = value.get("head_pipeline").filter(|one| !one.is_null()).or_else(|| value.get("pipeline"))?;
    let status = found.get("status")?.as_str()?;
    Some(match status {
        "success" => fact(tr("Pipeline: passed"), "success"),
        "failed" => fact(tr("Pipeline: failed"), "danger"),
        "canceled" | "skipped" => fact(trf!("Pipeline: {status}", status), "muted"),
        _ => fact(trf!("Pipeline: running ({status})", status), "warning"),
    })
}

/// 能不能合併
fn mergeable(value: &Value) -> Option<Fact> {
    Some(match text(value, "detailed_merge_status").as_str() {
        "mergeable" => fact(tr("Ready to merge"), "success"),
        "not_approved" => fact(tr("Nobody has approved yet"), "warning"),
        "requested_changes" => fact(tr("Review: changes requested"), "danger"),
        "conflict" => fact(tr("Conflicts with the target branch"), "danger"),
        "discussions_not_resolved" => fact(tr("There are unresolved discussions"), "warning"),
        "need_rebase" => fact(tr("Needs a rebase"), "warning"),
        "ci_must_pass" => fact(tr("The pipeline has to pass first"), "warning"),
        "" | "not_open" | "draft_status" | "checking" | "unchecked" | "preparing" | "ci_still_running" => return None,
        other => fact(trf!("Cannot be merged yet ({other})", other), "warning"),
    })
}

fn current(value: &Value) -> Current {
    let facts = pipeline(value).into_iter().chain(mergeable(value)).collect();
    let state = state(value);
    Current {
        request: request(value).marked(state),
        open: state.is_open(),
        base: text(value, "target_branch"),
        facts,
        ..Current::default()
    }
}

/// 失敗的工作；允許失敗的不算
fn failures(jobs: &[Value]) -> Vec<Check> {
    let counts = |one: &&Value| !one.get("allow_failure").and_then(Value::as_bool).unwrap_or_default();
    let id = |one: &Value| one.get("id").and_then(Value::as_u64).map_or_default(|id| id.to_string());
    jobs.iter()
        .filter(counts)
        .map(|one| Check { name: text(one, "name"), url: text(one, "web_url"), job: id(one) })
        .collect()
}

/// 還沒解決的討論；系統自己寫的（改了標題、推了 commit）不算
pub fn comments(discussions: &[Value], request: &str, account: &str) -> Vec<Comment> {
    let flag = |one: &Value, key: &str| one.get(key).and_then(Value::as_bool).unwrap_or_default();
    let read = |one: &Value| {
        let notes = one.get("notes")?.as_array()?;
        let first = notes.first()?;
        if flag(first, "system") || (flag(first, "resolvable") && flag(first, "resolved")) {
            return None;
        }
        let said = notes.iter().filter(|note| !flag(note, "system")).map(|note| {
            let author = note.get("author").map_or_default(username);
            let id = note.get("id").map_or_default(|number| notes::id(NOTE, number));
            Note { id, mine: author == account, author, body: text(note, "body") }
        });
        let found = joined(said.collect())?;
        let id = first.get("id").and_then(Value::as_u64).unwrap_or_default();
        let position = first.get("position");
        let line = |key| position.and_then(|at| at.get(key)).and_then(Value::as_u64);
        // 留在被刪掉那一行的只有改之前的行號
        let removed = line("new_line").is_none() && line("old_line").is_some();
        let [path, number] = if removed { ["old_path", "old_line"] } else { ["new_path", "new_line"] };
        Some(Comment {
            removed,
            url: format!("{request}#note_{id}"),
            path: position.map_or_default(|at| text(at, path)),
            line: line(number),
            ..found
        })
    };
    discussions.iter().filter_map(read).collect()
}

/// 失敗的檢查與留言；查不到的原因加進 `problems`
fn feedback(directory: &Path, value: &Value, account: &str, found: &mut Current, problems: &mut Vec<String>) {
    let pipeline = value.get("head_pipeline").filter(|one| text(one, "status") == "failed");
    if let Some(id) = pipeline.and_then(|one| one.get("id")).and_then(Value::as_u64) {
        match list(directory, &format!("pipelines/{id}/jobs?scope[]=failed&per_page=50")) {
            Ok(jobs) => found.failed = failures(&jobs),
            Err(problem) => problems.push(problem),
        }
    }
    match discussions(&Site::here(directory, Forge::GitLab), number(value)) {
        Ok(all) => found.comments = comments(&all, &found.request.url, account),
        Err(problem) => problems.push(problem),
    }
}

/// 最多逐一問幾個 MR 有沒有人 review 過（清單上沒寫），與同時問幾個
const ASKED: usize = 40;
const AT_ONCE: usize = 8;

/// 開啟中的 MR，附上要處理的理由
fn open(directory: &Path, account: &str) -> Result<Vec<Entry>, String> {
    let all = list(directory, &format!("merge_requests?state=opened&order_by=updated_at&per_page={REQUESTS}"))?;
    let site = Site::here(directory, Forge::GitLab);
    // 自己的先問，草稿也要：失敗與要求修改都要處理。別人的草稿不等人 review，除非已經請了使用者
    let (own, others): (Vec<&Value>, Vec<&Value>) = all.iter().partition(|one| author(one) == account);
    let waits = |one: &Value| {
        state(one) == MrState::Open || listed(one, None, account).reasons.contains(&Reason::ReviewRequested)
    };
    let own = own.into_iter().map(|one| (number(one), true));
    let others = others.into_iter().filter(|one| waits(one)).map(|one| (number(one), false));
    let wanted: Vec<(u64, bool)> = own.chain(others).take(ASKED).collect();
    let mut known = Vec::new();
    for some in wanted.chunks(AT_ONCE) {
        known.extend(thread::scope(|scope| {
            // 先全部開始，再一個一個等
            let mut asked = Vec::with_capacity(some.len());
            for &(one, mine) in some {
                asked.push((one, scope.spawn(move || opinions(&site, one, account, mine))));
            }
            asked.into_iter().filter_map(|(one, thread)| Some((one, thread.join().ok()?))).collect::<Vec<_>>()
        }));
    }
    let of = |one: &Value| known.iter().find(|(asked, _)| *asked == number(one)).map(|(_, found)| found);
    Ok(all.iter().map(|one| listed(one, of(one), account)).collect())
}

/// 還沒做的待辦裡，這個 repo 的 MR
fn unread(directory: &Path) -> Result<Vec<Unread>, String> {
    let site = Site::here(directory, Forge::GitLab);
    let project = plain(&project(directory)?, "id");
    let found = site.global(&format!("todos?state=pending&type=MergeRequest&project_id={project}&per_page=100"));
    Ok(todos(&found.map_err(|problem| trf!("Could not read the to-dos on GitLab: {problem}", problem))?))
}

fn project(directory: &Path) -> Result<Value, String> {
    Site::here(directory, Forge::GitLab).get("")
}

fn todos(value: &Value) -> Vec<Unread> {
    let read = |one: &Value| {
        let target = one.get("target")?;
        let request = request(target);
        Some(Unread { id: plain(one, "id"), url: request.url, reference: request.reference, title: request.title })
    };
    value.as_array().into_iter().flatten().filter_map(read).collect()
}

/// 目前分支的 MR
fn of_branch(directory: &Path, branch: &str, account: &str, problems: &mut Vec<String>) -> Option<Current> {
    let latest = run(gitlab::command(directory, branch)).ok().and_then(|json| gitlab::parse(&json))?;
    let one = format!("merge_requests/{}", latest.number);
    let value = query(directory, &one).map_err(|problem| problems.push(problem)).ok()?;
    let mut found = current(&value);
    found.closes = list(directory, &format!("{one}/closes_issues"))
        .map_or_else(|_unsupported| Vec::new(), |all| all.iter().map(issue).collect());
    if found.open {
        feedback(directory, &value, account, &mut found, problems);
    }
    Some(found)
}

pub fn fetch(directory: &Path, branch: &str) -> Result<Board, String> {
    let account = Site::here(directory, Forge::GitLab).account()?;
    let mut board = Board { branch: branch.to_owned(), ..Board::default() };
    let mut problems = Vec::new();
    // 互不相依的一起問
    let (requests, issues, unread) = thread::scope(|scope| {
        let issues = scope.spawn(|| list(directory, &format!("issues?state=opened&per_page={LIMIT}")));
        let unread = scope.spawn(|| unread(directory));
        let requests = scope.spawn(|| open(directory, &account));
        if !branch.is_empty() {
            board.current = of_branch(directory, branch, &account, &mut problems);
        }
        let stopped = || tr("The query failed").to_owned();
        (
            requests.join().unwrap_or_else(|_panic| Err(stopped())),
            issues.join().unwrap_or_else(|_panic| Err(stopped())),
            unread.join().unwrap_or_else(|_panic| Err(stopped())),
        )
    });
    board.requests = requests?;
    if board.requests.len() >= REQUESTS {
        problems.push(trf!("Only the {count} MRs that changed last are listed", count = REQUESTS));
    }
    match issues {
        Ok(found) => board.issues = found.iter().map(issue).collect(),
        Err(problem) => problems.push(problem),
    }
    let unread = unread.unwrap_or_else(|problem| {
        problems.push(problem);
        Vec::new()
    });
    settle(&mut board, unread);
    board.problems = problems;
    Ok(board)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::pending::Reason;
    use super::{Opinions, comments, current, failures, listed, todos};

    #[test]
    fn an_mr_waits_for_whoever_has_not_reviewed_it() {
        let value = |author: &str, reviewers: &[&str], status: &str| {
            let reviewers: Vec<_> = reviewers.iter().map(|one| json!({ "username": one })).collect();
            json!({ "iid": 7, "state": "opened", "author": { "username": author }, "reviewers": reviewers,
                "detailed_merge_status": status })
        };
        let why = |given, reviewed, done| {
            listed(&given, Some(&Opinions { reviewed, done, ..Opinions::default() }), "me").reasons
        };
        assert_eq!(why(value("mei", &["me"], "mergeable"), false, false), [Reason::ReviewRequested]);
        // review 過了，GitLab 還是把人留在 reviewer 裡
        assert_eq!(why(value("mei", &["me"], "mergeable"), true, true), []);
        // 沒有核准規則時狀態是可以合併，但其實沒有人看過
        assert_eq!(why(value("me", &[], "mergeable"), false, false), [Reason::WaitingForReview]);
        assert_eq!(why(value("me", &["lin"], "requested_changes"), true, false), [Reason::ChangesRequested]);
        assert_eq!(listed(&value("me", &[], "mergeable"), None, "me").reasons, []);
        // 清單上只寫有衝突，或專案不擋合併：照問到的
        let troubled =
            Opinions { reviewed: true, done: false, troubles: vec![Reason::ChangesRequested, Reason::ChecksFailed] };
        for status in ["conflict", "mergeable"] {
            let own = listed(&value("me", &["lin"], status), Some(&troubled), "me").reasons;
            assert_eq!(own, [Reason::ChangesRequested, Reason::ChecksFailed], "{status}");
            assert_eq!(listed(&value("mei", &["lin"], status), Some(&troubled), "me").reasons, [], "{status}");
        }
    }

    #[test]
    fn a_to_do_points_at_its_mr() {
        let found = todos(&json!([{ "id": 5, "target": { "iid": 7, "title": "t", "web_url": "u" } }]));
        assert_eq!((found[0].id.as_str(), found[0].reference.as_str(), found[0].url.as_str()), ("5", "!7", "u"));
    }

    #[test]
    fn sums_up_the_pipeline_and_whether_it_can_merge() {
        let value = json!({
            "iid": 12, "title": "t", "state": "opened", "web_url": "u",
            "head_pipeline": { "status": "failed" }, "detailed_merge_status": "not_approved",
        });
        let found = current(&value);
        let facts: Vec<&str> = found.facts.iter().map(|one| one.text.as_str()).collect();
        assert_eq!(facts, ["Pipeline: failed", "Nobody has approved yet"]);
        assert_eq!((found.request.reference.as_str(), found.request.note.as_str()), ("!12", "Open"));
    }

    #[test]
    fn open_discussions_and_jobs_that_matter_are_left() {
        let jobs = [
            json!({ "id": 5, "name": "test", "web_url": "j" }),
            json!({ "id": 6, "name": "optional", "allow_failure": true }),
        ];
        let found: Vec<(String, String)> = failures(&jobs).into_iter().map(|one| (one.name, one.job)).collect();
        assert_eq!(found, [("test".to_owned(), "5".to_owned())]);
        let note = |body: &str| json!({ "id": 9, "body": body, "author": { "username": "mei" } });
        let mut system = note("changed the title");
        system["system"] = true.into();
        let mut resolved = note("好了");
        (resolved["resolvable"], resolved["resolved"]) = (true.into(), true.into());
        let mut code = note("這裡漏了");
        (code["resolvable"], code["resolved"]) = (true.into(), false.into());
        code["position"] = json!({ "new_path": "a.rs", "new_line": 3 });
        let mut gone = note("為什麼刪");
        gone["position"] = json!({ "new_path": "b.rs", "old_path": "a.rs", "new_line": null, "old_line": 7 });
        let deleted = comments(&[json!({ "notes": [gone] })], "u", "mei");
        assert_eq!((deleted[0].place().as_str(), deleted[0].removed), ("a.rs:7", true));
        let all = [system, resolved, code, note("看過了")].map(|one| json!({ "notes": [one] }));
        let left = comments(&all, "u", "mei");
        assert!(left[0].notes[0].mine && left[0].notes[0].id == "note:9");
        let shown: Vec<(String, &str, &str)> =
            left.iter().map(|one| (one.place(), one.url.as_str(), one.body.as_str())).collect();
        assert_eq!(shown, [("a.rs:3".to_owned(), "u#note_9", "這裡漏了"), (String::new(), "u#note_9", "看過了")]);
    }
}
