use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use super::{add, add_replacing, answer, begin, clear, edit, facts, finish, get, list, reject, remove, resolve};
use crate::actions::{Context, session};
use crate::model::approval::reply::{Link, Reply};
use crate::model::approval::{Content, Item, State};

fn git(directory: &Path, arguments: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
    let status = Command::new("git").arg("-C").arg(directory).args(who).args(arguments).status().unwrap();
    assert!(status.success(), "{arguments:?}");
}

/// 有一個 commit、目前在 `feat` 分支的 repo，`origin` 是旁邊的 bare repo
fn project() -> (TempDir, Context, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("project");
    fs::create_dir_all(&directory).unwrap();
    git(root.path(), &["init", "-q", "--bare", "origin.git"]);
    git(&directory, &["init", "-q", "-b", "feat"]);
    git(&directory, &["remote", "add", "origin", "../origin.git"]);
    git(&directory, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let context = Context::at(root.path());
    (root, context, fs::canonicalize(directory).unwrap())
}

fn written(title: &str, body: &str) -> Content {
    Content { title: title.to_owned(), body: body.to_owned(), ..Content::default() }
}

#[test]
fn missing_or_strange_details_are_refused_when_proposed() {
    let (root, context, directory) = project();
    let to = |target: &str| Content { target: target.to_owned(), ..written("t", "b") };
    for (kind, content, reason) in [
        ("github:nope", written("t", "b"), "No category “github:nope”"),
        ("github:issue", written("", "b"), "title"),
        ("github:issue", written("a\nb", "b"), "single line"),
        ("github:issue", written("t", &"x".repeat(60_001)), "too long"),
        ("github:pr-comment", to("-1"), "number"),
        ("github:merge", to("12"), "--commit"),
        ("github:merge", Content { commit: "nope".to_owned(), ..to("12") }, "No commit"),
        ("github:pr", Content { branch: "gone".to_owned(), ..written("t", "") }, "No local branch"),
        ("github:pr", Content { base: "-x".to_owned(), ..written("t", "") }, "not a branch name"),
        ("github:release", to("-v1"), "tag"),
        ("github:review", Content { file: "a.rs".to_owned(), ..to("12") }, "line number"),
        ("jira:comment", to("team-1"), "Jira issue key"),
        ("jira:issue", Content { project: "x".to_owned(), ..written("t", "") }, "project"),
    ] {
        let refused = add(&context, &directory, kind, content, None).unwrap_err().to_string();
        assert!(refused.contains(reason), "{kind}: {refused}");
    }
    let outside = add(&context, root.path(), "github:issue", written("t", "b"), None).unwrap_err();
    assert!(outside.to_string().contains("git repo"));
    assert_eq!(list(&context, None).unwrap(), []);
}

#[test]
fn a_push_sends_the_commit_that_was_shown_once() {
    let (root, context, directory) = project();
    let extra = Content { target: "9".to_owned(), draft: true, ..Content::default() };
    let item = add(&context, &directory, "git:push", extra, None).unwrap();
    // 用不到的欄位不留在卡片上
    assert_eq!(facts(&item), format!("push {} to feat", item.content.commit.get(..7).unwrap()));
    git(&directory, &["commit", "-q", "--allow-empty", "-m", "later"]);

    let started = begin(&context, item.id.get(..4).unwrap()).unwrap();
    for again in [begin(&context, &item.id).err(), reject(&context, &item.id, "", false).err()] {
        assert!(again.unwrap().to_string().contains("Sending"));
    }
    assert!(remove(&context, &item.id).is_err() && edit(&context, &item.id, Some("x"), None).is_err());
    assert_eq!(finish(&context, &started).unwrap().state, State::Done);
    assert_eq!(am_git::commit_of(&root.path().join("origin.git"), "feat").unwrap(), item.content.commit);
    assert!(begin(&context, &item.id).is_err(), "做完就不能再送");
    assert_eq!((clear(&context, &directory).unwrap(), list(&context, None).unwrap().len()), (1, 0));
}

#[test]
fn a_failure_says_why_and_can_be_tried_again() {
    let (_root, context, directory) = project();
    git(&directory, &["remote", "set-url", "origin", "../nowhere.git"]);
    let item = add(&context, &directory, "git:push", Content::default(), None).unwrap();
    let failed = finish(&context, &begin(&context, &item.id).unwrap()).unwrap();
    assert_eq!(failed.state, State::Failed);
    assert_ne!(failed.note, "");
    git(&directory, &["remote", "set-url", "origin", "../origin.git"]);
    assert_eq!(finish(&context, &begin(&context, &item.id).unwrap()).unwrap().state, State::Done);
}

#[test]
fn items_are_seen_from_every_folder_above_and_from_the_main_repository() {
    let (root, context, directory) = project();
    let linked = root.path().join("elsewhere");
    git(&directory, &["worktree", "add", "-q", "-b", "side", linked.to_str().unwrap()]);
    let own = add(&context, &directory, "acceptance:web", written("a", "b"), None).unwrap();
    let side = add(&context, &linked, "github:issue", written("a", "b"), None).unwrap();
    let seen = |at: &Path| list(&context, Some(at)).unwrap().iter().map(|one| one.id.clone()).collect::<Vec<_>>();
    assert_eq!(seen(&directory), [side.id.as_str(), &own.id]);
    assert_eq!(seen(&linked), [side.id.as_str()]);
    assert_eq!(seen(root.path()).len(), 2);
}

#[test]
fn the_user_can_reword_an_item_and_send_it_back() {
    let (_root, context, directory) = project();
    let origin = session::create(&context, &directory, "提案的", "").unwrap();
    let item = add(&context, &directory, "proposal:plan", written("a", "b"), Some(&origin.id)).unwrap();
    assert_eq!(item.session, Some(origin.id));
    assert!(edit(&context, &item.id, None, Some(" ")).is_err(), "內容是必要的");
    let changed = edit(&context, &item.id, Some(" c "), None).unwrap();
    assert_eq!((changed.content.title.as_str(), changed.content.body.as_str()), ("c", "b"));
    // 沒寫原因不叫醒 agent
    assert_eq!(reject(&context, &item.id, " ", false).unwrap(), "Sent back");
    let Item { state, .. } = get(&context, &item.id).unwrap();
    assert_eq!(state, State::Rejected);

    let accepted = add(&context, &directory, "acceptance:ios", written("a", "b"), Some("unknown")).unwrap();
    assert_eq!(accepted.session, None);
    let done = finish(&context, &begin(&context, &accepted.id).unwrap()).unwrap();
    assert_eq!((done.state, done.note.as_str()), (State::Done, "Accepted"));
    let gone = add(&context, &directory, "proposal:plan", written("a", "b"), None).unwrap();
    assert!(reject(&context, &gone.id, "先不要", false).unwrap().contains("No session proposed it"));
    assert_eq!(get(&context, &gone.id).unwrap().note, "先不要");
}

fn asked(multi: bool) -> Content {
    let options = ["Redis", "記憶體"].map(str::to_owned).to_vec();
    Content { options, multi, recommend: Some(2), ..written("放哪裡？", "") }
}

fn picked(picks: &[usize], comment: &str) -> Reply {
    Reply { picks: picks.to_vec(), comment: comment.to_owned(), ..Reply::default() }
}

#[test]
fn a_question_takes_only_answers_that_make_sense() {
    let (_root, context, directory) = project();
    let link = |url: &str| Content { links: vec![Link::parse(url)], ..asked(false) };
    for (content, reason) in [
        (Content { recommend: Some(3), ..asked(false) }, "no option 3"),
        (Content { options: vec![" ".to_owned()], ..asked(false) }, "single line"),
        (link("file:///etc"), "not a web address"),
    ] {
        let refused = add(&context, &directory, "question", content, None).unwrap_err().to_string();
        assert!(refused.contains(reason), "{refused}");
    }
    let one = add(&context, &directory, "question", asked(false), None).unwrap();
    assert_eq!(one.kind, "question:ask");
    assert!(begin(&context, &one.id).unwrap_err().to_string().contains("needs an answer"));
    for (reply, reason) in [
        (picked(&[3], ""), "no option 3"),
        (picked(&[0], ""), "no option 0"),
        (picked(&[1, 2], ""), "Only one"),
        (picked(&[], " "), "Choose an option"),
    ] {
        let refused = answer(&context, &one.id, reply).unwrap_err().to_string();
        assert!(refused.contains(reason), "{refused}");
    }
    // 沒有 session 接：答案留在卡片上
    let done = finish(&context, &answer(&context, &one.id, picked(&[], "都不要")).unwrap()).unwrap();
    assert_eq!((done.state, done.reply.unwrap().comment.as_str()), (State::Done, "都不要"));
    assert!(done.note.contains("only kept here"), "{}", done.note);
    let many = add(&context, &directory, "question", asked(true), None).unwrap();
    assert!(answer(&context, &many.id, picked(&[], "")).is_ok(), "可以選好幾個時，都不選也是答案");
    let push = add(&context, &directory, "git:push", asked(true), None).unwrap();
    assert_eq!(push.content.options, Vec::<String>::new());
    assert!(answer(&context, &push.id, picked(&[], "x")).is_err());
}

#[test]
fn a_new_card_replaces_one_that_is_still_waiting() {
    let (_root, context, directory) = project();
    let first = add(&context, &directory, "question", asked(false), None).unwrap();
    let again = |kind: &str, old: &str| add_replacing(&context, &directory, kind, written("新", "b"), None, Some(old));
    assert!(again("acceptance:web", &first.id).is_err(), "不同類的不能取代");
    let second = again("question", &first.id).unwrap();
    assert_eq!(second.replaces.as_ref(), Some(&first.id));
    let old = get(&context, &first.id).unwrap();
    assert_eq!((old.state, old.replaced_by.as_ref()), (State::Replaced, Some(&second.id)));
    finish(&context, &answer(&context, &second.id, picked(&[], "用舊的")).unwrap()).unwrap();
    let refused = again("question", &second.id).unwrap_err().to_string();
    assert!(refused.contains("already handled") && refused.contains("用舊的"), "{refused}");
    assert_eq!(list(&context, None).unwrap().len(), 2, "被拒絕的沒有留下新卡");
}

#[test]
fn an_agent_closes_its_own_card_with_a_reason() {
    let (_root, context, directory) = project();
    let card = add(&context, &directory, "question", asked(false), None).unwrap();
    assert!(resolve(&context, &card.id, " ").is_err(), "沒寫原因");
    let closed = resolve(&context, &card.id, " 自己查到了 ").unwrap();
    assert_eq!((closed.state, closed.note.as_str()), (State::Resolved, "自己查到了"));
    assert!(!closed.waiting() && closed.state.handled());
    assert!(resolve(&context, &card.id, "再一次").is_err(), "結案的不能再改");
    assert!(answer(&context, &card.id, picked(&[1], "")).is_err());
}

/// 對方的工作目錄不見了：答案與原因都留著，之後可以再送
#[test]
fn a_reply_that_could_not_be_delivered_can_be_sent_again() {
    let (_root, context, directory) = project();
    let trusted = serde_json::json!({"projects": {&*directory.to_string_lossy(): {"hasTrustDialogAccepted": true}}});
    fs::create_dir_all(&context.local.home).unwrap();
    fs::write(context.local.home.join(".claude.json"), trusted.to_string()).unwrap();
    let gone = directory.join("gone");
    fs::create_dir_all(&gone).unwrap();
    let origin = session::create(&context, &gone, "t", "").unwrap();
    fs::remove_dir(&gone).unwrap();
    let question = add(&context, &directory, "question", asked(false), Some(&origin.id)).unwrap();
    let failed = finish(&context, &answer(&context, &question.id, picked(&[2], "先這樣")).unwrap()).unwrap();
    assert_eq!((failed.state, failed.reply), (State::Failed, Some(picked(&[2], "先這樣"))));
    let test = add(&context, &directory, "acceptance:web", written("a", "b"), Some(&origin.id)).unwrap();
    assert!(reject(&context, &test.id, "壞了", false).unwrap_err().to_string().contains("directory is gone"));
    let kept = get(&context, &test.id).unwrap();
    assert_eq!((kept.state, kept.reply.unwrap().comment.as_str()), (State::Pending, "壞了"));
}
