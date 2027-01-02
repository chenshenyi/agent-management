use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use am_plugin::{Method, Plugin as _, Query, Response};
use tempfile::TempDir;

use super::Changes;
use crate::actions::inspect::Target;
use crate::actions::remark::{self, Origin};
use crate::actions::{Context, approval, session, snapshot};
use crate::model::approval::Verdict;
use crate::model::remark::{Remarks, State};
use crate::model::review::{Request, Reviews};
use am_forge::board::feedback::Comment;
use am_git::request;

fn git(directory: &Path, arguments: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
    let status = Command::new("git").arg("-C").arg(directory).args(who).args(arguments).status().unwrap();
    assert!(status.success(), "{arguments:?}");
}

const KEY: &str = "github.com/o/r#7";

struct Stage {
    _root: TempDir,
    context: Context,
    directory: PathBuf,
    session: String,
    commit: String,
}

/// 一個有一回合的 session，與一個抓好的 MR（`feat` 改了 `a.txt`、加了 `b.txt`）
fn stage() -> Stage {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("repo");
    fs::create_dir_all(&directory).unwrap();
    let directory = fs::canonicalize(directory).unwrap();
    let save = |name: &str, text: &str| {
        fs::write(directory.join(name), text).unwrap();
        git(&directory, &["add", "."]);
        git(&directory, &["commit", "-q", "-m", name]);
    };
    git(&directory, &["init", "-q", "-b", "main"]);
    save("a.txt", "one\n");
    git(&directory, &["checkout", "-q", "-b", "feat"]);
    save("a.txt", "two\n");
    save("b.txt", "new\n");
    git(&directory, &["update-ref", "refs/pull/7/head", "feat"]);
    git(&directory, &["checkout", "-q", "main"]);
    let here = directory.to_str().unwrap();
    for mut one in [
        request::fetch_head(&directory, here, KEY, "refs/pull/7/head"),
        request::fetch_base(&directory, here, KEY, "main"),
    ] {
        assert!(one.status().unwrap().success());
    }
    let version = request::compose(&directory, KEY, "mei", "Faster").unwrap();
    let context = Context::at(root.path());
    let said = |line: Option<u64>, path: &str| Comment {
        url: "https://x/1".to_owned(),
        author: "lin".to_owned(),
        path: path.to_owned(),
        line,
        body: "hm".to_owned(),
        ..Comment::default()
    };
    let opened = Request {
        title: "Faster".to_owned(),
        author: "mei".to_owned(),
        base: "main".to_owned(),
        head: version.head,
        start: version.start,
        commit: version.commit.clone(),
        comments: vec![said(Some(1), "a.txt"), said(None, "")],
        folders: [directory.clone()].into(),
        ..Request::default()
    };
    let add = |all: &mut Reviews| {
        all.requests.insert(KEY.to_owned(), opened);
        Ok(())
    };
    context.reviews.update(add).unwrap();
    let made = session::create(&context, &directory, "t", "").unwrap();
    snapshot::take(&context, &made, "第一則訊息");
    fs::write(directory.join("a.txt"), "three\n").unwrap();
    Stage { _root: root, context, directory, session: made.id, commit: version.commit }
}

impl Stage {
    fn ask(&self, tab: &mut Changes, session: bool, (action, item, input): (&str, &str, &str)) -> Response {
        let given = |text: &str| Some(text.to_owned()).filter(|one| !one.is_empty());
        let query = Query {
            directory: Some(self.directory.clone()),
            session: session.then(|| self.session.clone()),
            action: given(action),
            item: given(item),
            input: Some(input.to_owned()),
            ..Query::default()
        };
        tab.call(Method::Tab, &query).unwrap()
    }

    /// 移除了 `removed` 的
    fn without(&self, removed: &str) -> Changes {
        let file = self.context.local.config_file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, format!("[plugins]\ndisabled = [{removed}]\n")).unwrap();
        Changes::new(self.context.clone())
    }
}

fn texts(found: &Response) -> Vec<&str> {
    found.rows.iter().map(|row| row.text.as_str()).collect()
}

const LOOK: (&str, &str, &str) = ("", "", "");

#[test]
fn turns_and_requests_share_the_tab() {
    let stage = stage();
    let mut tab = Changes::new(stage.context.clone());
    // 有 session 時先看回合，MR 在旁邊；沒有 session 就只有 MR，不必切換
    let first = stage.ask(&mut tab, true, LOOK);
    let names: Vec<_> = first.toggles.iter().map(|one| (one.title.as_str(), one.checked)).collect();
    assert_eq!((names, texts(&first)), (vec![("Session", true), ("#7", false)], vec!["第一則訊息"]));
    let alone = stage.ask(&mut tab, false, LOOK);
    assert_eq!(alone.toggles, []);
    assert_eq!(texts(&alone), ["#7 Faster", "a.txt", "b.txt", "Other comments", ""]);

    // 從 GitHub 分頁帶過來：切過去，並在中間欄打開那一版；之後一直停在這裡
    let opened = stage.ask(&mut tab, true, (&format!("open:{KEY}"), "", ""));
    let show = opened.show.unwrap();
    assert_eq!((show.commit.as_str(), show.version.unwrap().request.as_str()), (stage.commit.as_str(), KEY));
    let stays = stage.ask(&mut tab, true, LOOK);
    assert!(stays.toggles[1].checked && stays.show.is_none());
    assert_eq!((stays.rows[1].detail.as_str(), stays.rows[2].detail.as_str()), ("1 comment · M", "A"));
    assert_eq!(texts(&stage.ask(&mut tab, true, ("source:", "", ""))), ["第一則訊息"]);
}

#[test]
fn files_are_ticked_and_a_review_is_put_in_approvals() {
    let stage = stage();
    let mut tab = Changes::new(stage.context.clone());
    let mut ask = |action: &str, item: &str, input: &str| stage.ask(&mut tab, false, (action, item, input));
    let file = ask("", "", "").rows[1].id.clone();
    assert_eq!(ask("", &file, "").show.unwrap().path, "a.txt");
    assert_eq!(ask("toggle", &file, "").rows[1].checked, Some(true));
    assert!(ask("", "", "").lines[0].contains("1 of 2"));
    assert_eq!(ask("toggle", &file, "").rows[1].checked, Some(false));

    // 總評與每個結論的按鈕直接在清單上面；什麼都沒寫時只能核准
    let blank = ask("", "", "");
    let buttons = |found: &Response| -> Vec<(String, bool)> {
        found.commands.iter().map(|one| (one.title.clone(), one.disabled)).collect()
    };
    let expected = |off: bool| {
        [("Only comment", off), ("Approve the MR", false), ("Request changes", off)]
            .map(|(title, disabled)| (title.to_owned(), disabled))
    };
    assert_eq!(buttons(&blank), expected(true));
    assert!(ask("send:comment", "", "").message.contains("Write a summary"));
    let typed = ask(&format!("set:summary:{KEY}"), "", "Not yet");
    assert_eq!((buttons(&typed), typed.fields[0].value.as_str()), (expected(false).into(), "Not yet"));
    // 去看別的再回來，寫到一半的還在
    assert_eq!(ask(&format!("source:{KEY}"), "", "").fields[0].value, "Not yet");
    let sent = ask("send:request-changes", "", "");
    assert_eq!(sent.jump.unwrap().tab, "approval");
    let card = approval::list(&stage.context, None).unwrap().remove(0);
    assert_eq!((card.kind.as_str(), card.content.body.as_str()), ("github:submit-review", "Not yet"));
    assert_eq!((card.content.verdict, sent.fields[0].value.as_str()), (Some(Verdict::RequestChanges), ""));

    ask("close", "", "");
    let closed = ask("", "", "");
    assert!(closed.rows.is_empty() && closed.lines[0].contains("open an MR"));
}

#[test]
fn either_side_works_after_the_other_is_removed() {
    let stage = stage();
    let look = |removed: &str| stage.ask(&mut stage.without(removed), true, LOOK);
    let turns = look("\"review\"");
    assert!(turns.toggles.is_empty() && texts(&turns) == ["第一則訊息"]);
    let requests = look("\"snapshots\"");
    assert!(requests.toggles.is_empty() && requests.rows[0].text == "#7 Faster" && !requests.commands.is_empty());
    // 沒有核可就不能送出，沒有逐行意見照樣看得到別人的留言
    assert_eq!(look("\"snapshots\", \"approval\"").commands, []);
    assert_eq!(look("\"snapshots\", \"comments\"").rows[1].detail, "1 comment · M");
}

/// AI 的建議列在 MR 上面，點了打開 MR 那一版的檔案；按鈕先問要看什麼
#[test]
fn the_ai_can_review_the_mr() {
    let stage = stage();
    let mut tab = stage.without("");
    let origin = Origin {
        target: Target::open(&stage.directory).unwrap(),
        version: Some(stage.context.reviews.load().unwrap().requests[KEY].version(KEY)),
    };
    let place = remark::place(&origin, "b.txt", (1, 1), false).unwrap();
    remark::add(&stage.context, &origin, place, "Why?").unwrap();
    let suggest = |all: &mut Remarks| {
        all.requests.get_mut(KEY).unwrap()[0].state = State::Suggested;
        Ok(())
    };
    stage.context.remarks.update(suggest).unwrap();
    let found = stage.ask(&mut tab, false, LOOK);
    assert_eq!(texts(&found)[..2], ["1 AI suggestion to look at", "#7 Faster"]);
    assert!(found.corner.iter().any(|one| one.id == "ai:start"));
    let shown = stage.ask(&mut tab, false, ("", "ai:found", "")).show.unwrap();
    assert_eq!((shown.path.as_str(), &shown.commit), ("b.txt", &stage.commit));
    let topics = stage.ask(&mut tab, false, ("ai:start", "", "")).choose.unwrap();
    assert_eq!(topics.options.len(), 3);
    let levels = stage.ask(&mut tab, false, (&topics.action, "", "bugs")).choose.unwrap();
    assert_eq!(levels.item, "bugs");
    let without = stage.ask(&mut stage.without("\"ai-review\""), false, LOOK);
    assert!(texts(&without)[0] == "#7 Faster" && without.corner.iter().all(|one| one.id != "ai:start"));
}

/// 樹狀：資料夾可以收合（留言數加總）、一次勾完；回合也照同一個設定，重開還在
#[test]
fn files_can_be_shown_as_a_tree() {
    let stage = stage();
    let change = |all: &mut Reviews| {
        let one = all.requests.get_mut(KEY).unwrap();
        fs::create_dir_all(stage.directory.join("src/deep")).unwrap();
        for name in ["src/deep/c.txt", "src/deep/d.txt"] {
            fs::write(stage.directory.join(name), "new\n").unwrap();
        }
        git(&stage.directory, &["checkout", "-q", "-f", "feat"]);
        git(&stage.directory, &["add", "src"]);
        git(&stage.directory, &["commit", "-q", "-m", "deep"]);
        git(&stage.directory, &["update-ref", "refs/pull/7/head", "feat"]);
        let here = stage.directory.to_str().unwrap();
        assert!(request::fetch_head(&stage.directory, here, KEY, "refs/pull/7/head").status().unwrap().success());
        one.commit = request::compose(&stage.directory, KEY, "mei", "Faster").unwrap().commit;
        one.comments[0].path = "src/deep/c.txt".to_owned();
        Ok(())
    };
    stage.context.reviews.update(change).unwrap();
    let mut tab = Changes::new(stage.context.clone());
    let flat = stage.ask(&mut tab, false, LOOK);
    // 平行列出：檔名與所在資料夾分開
    assert_eq!(texts(&flat)[1..5], ["a.txt", "b.txt", "c.txt", "d.txt"]);
    let folders: Vec<&str> = flat.rows[1..5].iter().map(|row| row.folder.as_str()).collect();
    assert_eq!(folders, ["", "", "src/deep", "src/deep"]);
    assert_eq!(flat.more[0].title, "Show as tree");
    let tree = stage.ask(&mut tab, false, ("tree", "", ""));
    assert_eq!(texts(&tree)[1..6], ["src/deep", "c.txt", "d.txt", "a.txt", "b.txt"]);
    assert_eq!((tree.rows[1].expanded, tree.rows[1].checked, tree.rows[2].depth), (Some(true), Some(false), 1));
    assert_eq!((tree.rows[1].detail.as_str(), tree.rows[2].detail.as_str()), ("", "1 comment · A"));
    assert!(tree.rows[2].leaf && tree.rows[5].leaf && !tree.rows[1].leaf && !flat.rows[1].leaf);
    let folder = tree.rows[1].id.clone();
    let shown = stage.ask(&mut tab, false, ("", &tree.rows[3].id, "")).show.unwrap();
    assert_eq!(shown.path, "src/deep/d.txt");

    // 勾一個檔案不算整個資料夾；勾資料夾就是裡面全部，再按一次全部拿掉
    stage.ask(&mut tab, false, ("toggle", &tree.rows[2].id, ""));
    let ticked = stage.ask(&mut tab, false, ("toggle", &folder, ""));
    assert!(ticked.rows[1..4].iter().all(|row| row.checked == Some(true)) && ticked.lines[0].contains("2 of 4"));
    assert_eq!(stage.ask(&mut tab, false, ("toggle", &folder, "")).rows[1].checked, Some(false));
    let closed = stage.ask(&mut tab, false, ("", &folder, ""));
    assert!(closed.show.is_none() && closed.message.is_empty());
    assert_eq!(texts(&closed)[1..4], ["src/deep", "a.txt", "b.txt"]);
    assert_eq!(closed.rows[1].detail, "1 comment");

    let mut again = Changes::new(stage.context.clone());
    let turn = stage.ask(&mut again, true, ("source:", "", "")).rows[0].id.clone();
    let opened = stage.ask(&mut again, true, ("", &turn, ""));
    assert!(opened.rows.iter().any(|row| row.expanded == Some(true) && row.text == "src/deep" && row.depth == 1));
    assert_eq!(stage.ask(&mut again, true, ("view:list", "", "")).more[0].title, "Show as tree");
}
