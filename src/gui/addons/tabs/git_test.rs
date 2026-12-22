//! Git 分頁 plugin 的測試。

use std::fs;
use std::path::Path;
use std::process::Command;

use am_plugin::{Method, Plugin, Query, Response};

use super::git::Git;
use crate::actions::Context;

fn git(directory: &Path, arguments: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(arguments)
        .current_dir(directory)
        .status()
        .unwrap();
    assert!(status.success(), "{arguments:?}");
}

fn ask(plugin: &mut Git, directory: &Path, action: Option<&str>, item: Option<&str>, input: Option<&str>) -> Response {
    let query = Query {
        directory: Some(directory.to_path_buf()),
        action: action.map(str::to_owned),
        item: item.map(str::to_owned),
        input: input.map(str::to_owned),
        ..Query::default()
    };
    plugin.call(Method::Tab, &query).unwrap()
}

fn ids(response: &Response) -> Vec<&str> {
    response.rows.iter().map(|row| row.id.as_str()).collect()
}

/// 舊的 Git 分頁會做的事，通用分頁也都要做得到
#[test]
fn everything_the_old_git_tab_did_still_works() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("repo");
    fs::create_dir_all(directory.join("src")).unwrap();
    git(&directory, &["init", "-q"]);
    fs::write(directory.join("a.txt"), "one").unwrap();
    git(&directory, &["add", "."]);
    git(&directory, &["commit", "-qm", "start"]);
    fs::write(directory.join("a.txt"), "two").unwrap();
    fs::write(directory.join("src/new.rs"), "fn main() {}").unwrap();
    let mut plugin = Git::new(Context::at(root.path()));

    // 分區、狀態色、每個檔案與整區都有暫存按鈕；沒有訊息不能 commit
    let first = ask(&mut plugin, &directory, None, None, None);
    assert_eq!(ids(&first), ["h:unstaged", "f:unstaged:a.txt", "f:unstaged:src/new.rs"]);
    assert_eq!((first.lower[0].id.as_str(), first.split), ("h:history", 55));
    assert_eq!(first.rows[1].tone, "git-modified");
    assert_eq!(first.rows[2].tone, "git-untracked");
    assert_eq!(first.rows[0].buttons[0].id, "stage");
    assert!(first.commands[0].disabled);
    assert!(first.lines[0].starts_with("Branch "));

    // 點檔案：請主程式看它的 diff；點標題：收合
    let diff = ask(&mut plugin, &directory, None, Some("f:unstaged:a.txt"), None);
    let shown = diff.show.unwrap();
    assert_eq!((shown.path.as_str(), shown.diff, shown.staged), ("a.txt", true, false));
    assert!(diff.rows[1].selected);
    let closed = ask(&mut plugin, &directory, None, Some("h:unstaged"), None);
    assert_eq!(closed.rows[0].expanded, Some(false));
    assert_eq!(ids(&closed), ["h:unstaged"]);
    ask(&mut plugin, &directory, Some("open:unstaged"), None, None);

    // 暫存一個檔案：搬到已暫存；取消；整區暫存
    let staged = ask(&mut plugin, &directory, Some("stage"), Some("f:unstaged:a.txt"), None);
    assert!(staged.reload && ids(&staged).contains(&"f:staged:a.txt"), "{:?}", ids(&staged));
    assert!(ask(&mut plugin, &directory, Some("unstage"), Some("f:staged:a.txt"), None).reload);
    let all = ask(&mut plugin, &directory, Some("stage"), Some("h:unstaged"), None);
    assert_eq!(ids(&all)[0], "h:staged");

    // 樹狀：多一層資料夾，資料夾也能暫存、收合
    ask(&mut plugin, &directory, Some("view:tree"), None, None);
    let tree = ask(&mut plugin, &directory, None, None, None);
    assert!(ids(&tree).contains(&"d:staged:src"), "{:?}", ids(&tree));

    // commit：有暫存而且有訊息才能按；成功後訊息清空、中間欄重讀
    ask(&mut plugin, &directory, Some("set:message"), None, Some("兩個檔案"));
    let ready = ask(&mut plugin, &directory, None, None, None);
    assert!(!ready.commands[0].disabled && ready.fields[0].value == "兩個檔案" && ready.fields[0].multiline);
    let done = ask(&mut plugin, &directory, Some("commit"), None, None);
    assert!(done.reload && done.message.is_empty(), "{}", done.message);
    assert!(done.fields[0].replace && done.fields[0].value.is_empty());

    // 歷史：新的 commit 在最前面，點它展開動到的檔案並請主程式看整個 commit
    let history = ask(&mut plugin, &directory, None, None, None);
    let commit = history.lower.iter().find(|row| row.text == "兩個檔案").unwrap().id.clone();
    let opened = ask(&mut plugin, &directory, None, Some(&commit), None);
    assert_eq!(
        opened.show.map(|one| (one.commit, one.diff)),
        Some((commit.trim_start_matches("c:").to_owned(), false))
    );
    assert!(opened.lower.iter().any(|row| row.id.starts_with("cf:") && row.depth == 1));

    // 分隔線：拖完記下來（夾在 20～80）
    assert_eq!(ask(&mut plugin, &directory, Some("split:30"), None, None,).split, 30);
    assert_eq!(ask(&mut plugin, &directory, Some("split:99"), None, None).split, 80);

    // 條件記下來；不認得的動作是警告；不是 repo 只說一句話
    assert!(Git::new(Context::at(root.path())).saved.tree);
    assert_ne!(ask(&mut plugin, &directory, Some("nonsense"), None, None).message, "");
    let plain = root.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    assert_eq!(ask(&mut plugin, &plain, None, None, None).lines, ["This is not a git repo."]);
}
