use std::fs;
use std::path::Path;
use std::process::Command;

use am_plugin::{Method, Plugin, Query, Response};
use am_todo::Kind;

use super::Todo;
use crate::actions::{Context, session, todo};

fn ask(plugin: &mut Todo, directory: &Path, action: Option<&str>, item: Option<&str>, input: Option<&str>) -> Response {
    let query = Query {
        directory: Some(directory.to_path_buf()),
        action: action.map(str::to_owned),
        item: item.map(str::to_owned),
        input: input.map(str::to_owned),
        ..Query::default()
    };
    plugin.call(Method::Tab, &query).unwrap()
}

fn texts(response: &Response) -> Vec<(u32, &str)> {
    response.rows.iter().map(|row| (row.depth, row.text.as_str())).collect()
}

/// 舊的待辦分頁會做的事，通用分頁也都要做得到
#[test]
fn everything_the_old_todo_tab_did_still_works() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("project");
    fs::create_dir_all(&directory).unwrap();
    let mut plugin = Todo::new(Context::at(root.path()));

    assert_eq!(ask(&mut plugin, &directory, None, None, None).lines, ["This folder has no to-dos yet."]);
    ask(&mut plugin, &directory, Some("submit"), None, Some("第一項"));
    let first = ask(&mut plugin, &directory, None, None, None);
    let id = first.rows[0].id.clone();
    assert_eq!(first.placeholder, "New to-do (Enter)");
    assert_eq!(first.rows[0].checked, Some(false));

    // 新增子項目：之後的 Enter 加在它底下，加完回到最上層
    let waiting = ask(&mut plugin, &directory, Some("add-child"), Some(&id), None);
    assert!(waiting.placeholder.contains("第一項") && waiting.footer.iter().any(|one| one.id == "top-level"));
    let nested = ask(&mut plugin, &directory, Some("submit"), None, Some("子項目"));
    assert_eq!(texts(&nested), [(0, "第一項"), (1, "子項目")]);
    assert_eq!(ask(&mut plugin, &directory, None, None, None).placeholder, "New to-do (Enter)");

    // 類型：選單有勾、圖示照類型
    let kind = ask(&mut plugin, &directory, Some("kind:decision"), Some(&id), None);
    assert_eq!((kind.rows[0].id.as_str(), kind.rows[1].icon.as_str()), ("waiting:user", "question"));
    assert_eq!((kind.rows[1].tone.as_str(), kind.rows[1].detail_tone.as_str()), ("", "warning"));
    assert!(kind.rows[1].menu.iter().any(|one| one.id == "kind:decision" && one.checked));
    let running = ask(&mut plugin, &directory, Some("kind:running"), Some(&id), None);
    assert!(running.rows[0].spin);

    // 勾選：完成後圖示消失，出現「清除已完成」；清掉後子項目往上接
    let done = ask(&mut plugin, &directory, Some("toggle"), Some(&id), None);
    assert_eq!(
        (done.rows[0].checked, done.rows[0].icon.as_str(), done.rows[0].tone.as_str()),
        (Some(true), "", "muted")
    );
    assert!(done.footer.iter().any(|one| one.id == "clear-done"));
    let cleared = ask(&mut plugin, &directory, Some("clear-done"), None, None);
    assert_eq!(texts(&cleared), [(0, "子項目")]);

    // 篩選與移除
    let filtered = ask(&mut plugin, &directory, Some("filter:kind:review"), None, None);
    assert_eq!(filtered.lines, ["No to-dos match the filter."]);
    assert!(filtered.filters.iter().any(|one| one.id == "filter:kind:review" && one.checked && one.tucked));
    ask(&mut plugin, &directory, Some("filter:clear"), None, None);
    let sub = ask(&mut plugin, &directory, None, None, None).rows[0].id.clone();
    assert_eq!(texts(&ask(&mut plugin, &directory, Some("remove"), Some(&sub), None)), []);
    assert_ne!(ask(&mut plugin, &directory, Some("nonsense"), None, None).message, "");
}

/// 上層資料夾看得到底下每個資料夾與別處 worktree 的，動作改的是項目自己那一份
#[test]
fn a_folder_shows_the_to_dos_below_it_as_a_tree() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    let (api, linked) = (work.join("api"), root.path().join("elsewhere"));
    fs::create_dir_all(&api).unwrap();
    for arguments in [
        &["init", "-q"][..],
        &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x"],
        &["worktree", "add", "-q", "-b", "side", linked.to_str().unwrap()],
    ] {
        assert!(Command::new("git").arg("-C").arg(&api).args(arguments).status().unwrap().success());
    }
    let context = Context::at(root.path());
    let session = session::create(&context, &api, "修登入", "").unwrap();
    let add = |directory: &Path, text: &str, parent: Option<&str>, author: Option<&str>| {
        todo::add(&context, directory, todo::New { text, parent, session: author, ..todo::New::default() }).unwrap().id
    };
    add(&work, "最外面", None, None);
    let first = add(&api, "甲", None, Some(&session.id));
    let child = add(&api, "甲之一", Some(&first), None);
    add(&linked, "旁邊的", None, None);
    let mut plugin = Todo::new(context.clone());
    let shown = ask(&mut plugin, &work, None, None, None);
    let side = "api · elsewhere";
    let all =
        [(0, side), (1, "旁邊的"), (0, "work"), (1, "最外面"), (0, "api"), (1, "修登入"), (2, "甲"), (3, "甲之一")];
    assert_eq!(texts(&shown), all);
    // 收起一個項目，再收起資料夾
    let folded = ask(&mut plugin, &work, None, Some(&first), None);
    assert_eq!((folded.rows.len(), folded.rows[6].expanded), (7, Some(false)));
    let header = shown.rows[4].id.clone();
    assert_eq!(ask(&mut plugin, &work, None, Some(&header), None).rows.len(), 5);
    ask(&mut plugin, &work, Some("toggle"), Some(&child), None);
    ask(&mut plugin, &work, Some("add-child"), Some(&first), None);
    ask(&mut plugin, &work, Some("submit"), None, Some("甲之二"));
    let items = todo::list(&context, &api).unwrap();
    assert_eq!(items.iter().map(|one| one.done).collect::<Vec<_>>(), [false, true, false]);
    ask(&mut plugin, &work, Some("clear-done"), None, None);
    assert_eq!(todo::list(&context, &api).unwrap().len(), 2);
}

/// 四個狀態標籤：做完的 AI 項目不算「AI 在做」；沒選時只剩做完的也看得到
#[test]
fn the_status_chips_show_each_state_and_nothing_is_lost() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("project");
    fs::create_dir_all(&directory).unwrap();
    let context = Context::at(root.path());
    let add = |text: &str, kind| {
        todo::add(&context, &directory, todo::New { text, kind, ..todo::New::default() }).unwrap().id
    };
    let done = add("做完的", Kind::Running);
    todo::set_done(&context, &directory, &done, true).unwrap();
    let mut plugin = Todo::new(context.clone());
    assert_eq!(texts(&ask(&mut plugin, &directory, None, None, None)), [(0, "做完的")]);
    assert_eq!(texts(&ask(&mut plugin, &directory, Some("filter:running"), None, None)), []);
    add("正在做", Kind::Running);
    add("一般", Kind::Todo);
    let cases = [
        ("running", None, vec![(0, "正在做")]),
        ("done", Some("filter:done"), vec![(0, "做完的")]),
        ("open", Some("filter:open"), vec![(0, "正在做"), (0, "一般")]),
    ];
    for (name, action, shown) in cases {
        assert_eq!(texts(&ask(&mut plugin, &directory, action, None, None)), shown, "{name}");
    }
    let all = ask(&mut plugin, &directory, Some("filter:open"), None, None);
    assert_eq!(all.rows.len(), 3);
}

/// 在等的照等誰分區，寫了等什麼的看得到；使用者做完就跟記下它的 session 說
#[test]
fn what_an_item_waits_for_is_shown_and_its_session_hears_when_it_is_done() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("project");
    fs::create_dir_all(&directory).unwrap();
    let context = Context::at(root.path());
    let add = |text: &str| todo::add(&context, &directory, todo::New { text, ..todo::New::default() }).unwrap().id;
    let (first, second) = (add("合併"), add("改設定"));
    add("其他");
    let mut plugin = Todo::new(context.clone());
    let asked = ask(&mut plugin, &directory, Some("wait:others"), Some(&first), None);
    assert!(asked.placeholder.contains("合併") && asked.message.is_empty(), "{}", asked.message);
    let typed = ask(&mut plugin, &directory, Some("submit"), None, Some("MR 等 review https://x.test/1"));
    assert_eq!(
        texts(&typed),
        [(0, "Waiting for others"), (1, "合併"), (2, "MR 等 review"), (0, "Not waiting"), (1, "改設定"), (1, "其他")]
    );
    assert!(typed.rows[1].buttons.iter().any(|one| one.id == "link"));
    let mine = ask(&mut plugin, &directory, Some("owner:user"), Some(&second), None);
    assert_eq!(texts(&mine)[..2], [(0, "Waiting for you"), (1, "改設定")]);
    let folded = ask(&mut plugin, &directory, None, Some("waiting:others"), None);
    assert!(!folded.rows.iter().any(|one| one.text == "合併"));
    let only = ask(&mut plugin, &directory, Some("filter:waiting:user"), None, None);
    assert_eq!(texts(&only), [(0, "Waiting for you"), (1, "改設定")]);
    ask(&mut plugin, &directory, Some("filter:waiting:user"), None, None);

    // 沒有 session 記下它：先問要不要開新的，沒回答就什麼都沒變
    let confirm = ask(&mut plugin, &directory, Some("tell"), Some(&second), None).confirm.unwrap();
    assert_eq!((confirm.action.as_str(), confirm.item.as_str()), ("tell-new", second.as_str()));
    assert!(todo::list(&context, &directory).unwrap().iter().all(|one| !one.done));
    let free = ask(&mut plugin, &directory, Some("wait:none"), Some(&first), None);
    assert!(!free.rows.iter().any(|one| one.id == "waiting:others"));
}
