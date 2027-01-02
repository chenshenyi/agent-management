use std::fs::{self, File, FileTimes};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, SystemTime};

use am_core::problem::{Outcome, Problem};
use am_plugin::{Method, Plugin as _, Query, Response, TabRow};

use super::Cleanup;
use crate::actions::Context;

/// 完整問一次：分析在背景跑，等到不必再問
fn ask(tab: &mut Cleanup, directory: &Path, action: &str, item: &str) -> Response {
    let given = |text: &str| Some(text.to_owned()).filter(|one| !one.is_empty());
    let mut query = Query {
        directory: Some(directory.to_path_buf()),
        action: given(action),
        item: given(item),
        ..Query::default()
    };
    let mut found = tab.call(Method::Tab, &query).unwrap();
    let first = found.clone();
    (query.action, query.item) = (None, None);
    while found.pending {
        thread::sleep(Duration::from_millis(5));
        found = tab.call(Method::Tab, &query).unwrap();
    }
    Response { confirm: first.confirm, message: first.message, ..found }
}

fn git(directory: &Path, arguments: &[&str]) {
    let mut command = Command::new("git");
    command.arg("-C").arg(directory).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(arguments);
    assert!(command.output().unwrap().status.success(), "{arguments:?}");
}

/// 寫一個 2 MB 的檔案，時間是很久以前
fn old(file: &Path) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, vec![1_u8; 2 << 20]).unwrap();
    age(file);
}

fn age(file: &Path) {
    let past = SystemTime::now() - Duration::from_hours(24 * 30);
    File::options().write(true).open(file).unwrap().set_times(FileTimes::new().set_modified(past)).unwrap();
}

/// 一個很久沒動的專案：`target` 認得，`data` 不認得
fn project(root: &Path) -> PathBuf {
    let shop = root.join("shop");
    fs::create_dir_all(&shop).unwrap();
    git(&shop, &["init", "-q", "-b", "main"]);
    fs::write(shop.join(".gitignore"), "target/\ndata/\n.env\n").unwrap();
    fs::write(shop.join("Cargo.toml"), "").unwrap();
    fs::write(shop.join(".env"), "KEY").unwrap();
    git(&shop, &["add", "."]);
    git(&shop, &["commit", "-qm", "first"]);
    old(&shop.join("target/debug/app"));
    old(&shop.join("data/real"));
    for file in [".git/logs/HEAD", ".git/index"] {
        age(&shop.join(file));
    }
    fs::canonicalize(shop).unwrap()
}

fn checks(response: &Response) -> Vec<(&str, Option<bool>)> {
    let items = response.rows.iter().filter(|row| row.id.starts_with("item:"));
    items.map(|row: &TabRow| (row.text.as_str(), row.checked)).collect()
}

fn item(path: &Path) -> String {
    format!("item:{}", path.display())
}

/// 只在測試的暫存資料夾裡刪，不碰真的垃圾桶
fn fake_trash(path: &Path) -> Outcome {
    fs::remove_dir_all(path).map_err(|error| Problem::io("remove", path, &error))
}

#[test]
fn only_what_is_recognized_and_old_is_selected_and_only_what_was_confirmed_goes() {
    let root = tempfile::tempdir().unwrap();
    let shop = project(root.path());
    let mut tab = Cleanup { trash: fake_trash, ..Cleanup::new(Context::at(root.path())) };
    let shown = ask(&mut tab, &shop, "", "");
    assert_eq!(checks(&shown), [("data", Some(false)), ("target", Some(true))]);
    assert_eq!(shown.lines, ["2.0 MB of 4.0 MB selected"]);
    // 密鑰檔很小，只算在「太小」裡，永遠不會列出來
    assert!(shown.rows.iter().any(|row| row.text.contains("not listed: 1")), "{:?}", shown.rows);

    // 展開看為什麼
    let opened = ask(&mut tab, &shop, "", &item(&shop.join("target")));
    assert!(opened.rows.iter().any(|row| row.text == "Made again by cargo build"));

    // 不認得的可以自己勾，確認時另外說
    ask(&mut tab, &shop, "toggle", &item(&shop.join("data")));
    let confirm = ask(&mut tab, &shop, "clean", "").confirm.unwrap();
    assert!(confirm.text.starts_with("Move 2 items (4.0 MB)") && confirm.warning.contains("data"), "{confirm:?}");
    ask(&mut tab, &shop, "toggle", &item(&shop.join("data")));
    let usual = ask(&mut tab, &shop, "clean", "").confirm.unwrap();
    assert!(usual.text.starts_with("Move 1 item (") && usual.warning.is_empty(), "{usual:?}");

    let done = ask(&mut tab, &shop, "confirm-clean", "");
    assert!(done.lines[0].starts_with("Moved 1 item (2.0 MB) to the Trash"), "{:?}", done.lines);
    assert_eq!(checks(&done), [("data", Some(false))]);
    assert!(!shop.join("target").exists() && shop.join("data/real").exists() && shop.join(".env").exists());
    // 自己勾過的清掉之後又出現：是新的東西，不沿用上次的勾選。別的範圍也重新分析
    ask(&mut tab, &shop, "everything", "");
    ask(&mut tab, &shop, "folder", "");
    ask(&mut tab, &shop, "toggle", &item(&shop.join("data")));
    assert!(ask(&mut tab, &shop, "clean", "").confirm.is_some());
    assert_eq!(checks(&ask(&mut tab, &shop, "confirm-clean", "")), []);
    assert_eq!(tab.runs.len(), 1);
    old(&shop.join("data/real"));
    assert_eq!(checks(&ask(&mut tab, &shop, "again", "")), [("data", Some(false))]);
    // 沒有問過就確認：什麼都不做
    ask(&mut tab, &shop, "confirm-clean", "");
    assert!(shop.join("data/real").exists());
}

#[test]
fn what_other_worktrees_share_is_not_selected_and_is_pointed_out() {
    let root = tempfile::tempdir().unwrap();
    let shop = project(root.path());
    let other = root.path().join("other");
    git(&shop, &["worktree", "add", "-q", "-b", "side", other.to_str().unwrap()]);
    symlink(shop.join("target"), other.join("target")).unwrap();
    for file in [".git/logs/HEAD", ".git/index"] {
        age(&shop.join(file));
    }
    let mut tab = Cleanup { trash: fake_trash, ..Cleanup::new(Context::at(root.path())) };
    // 從另一個 worktree 看也是同一份；連結本身不列
    let shown = ask(&mut tab, &other, "", "");
    assert_eq!(checks(&shown), [("data", Some(false)), ("target", Some(false))]);
    let opened = ask(&mut tab, &other, "", &item(&shop.join("target")));
    assert!(opened.rows.iter().any(|row| row.text == "1 worktree uses it through a link"), "{:?}", opened.rows);
    ask(&mut tab, &other, "toggle", &item(&shop.join("target")));
    let confirm = ask(&mut tab, &other, "clean", "").confirm.unwrap();
    assert!(confirm.warning.contains("Used by other worktrees too:"), "{confirm:?}");
}

#[test]
fn what_changed_after_the_question_stays() {
    let root = tempfile::tempdir().unwrap();
    let shop = project(root.path());
    let mut tab = Cleanup { trash: fake_trash, ..Cleanup::new(Context::at(root.path())) };
    assert!(ask(&mut tab, &shop, "", "").rows.len() > 1);
    assert!(ask(&mut tab, &shop, "clean", "").confirm.is_some());
    // 又開始建置了
    fs::write(shop.join("target/debug/new"), "x").unwrap();
    let kept = ask(&mut tab, &shop, "confirm-clean", "");
    assert!(kept.lines.iter().any(|line| line.contains("last two minutes")), "{:?}", kept.lines);
    assert!(shop.join("target/debug/app").exists());

    // 確認之前有檔案進了版本控制：整個資料夾不再是忽略的
    age(&shop.join("target/debug/new"));
    let row = item(&shop.join("target"));
    if checks(&ask(&mut tab, &shop, "again", "")).contains(&("target", Some(false))) {
        ask(&mut tab, &shop, "toggle", &row);
    }
    assert!(ask(&mut tab, &shop, "clean", "").confirm.is_some());
    git(&shop, &["add", "-f", "target/debug/new"]);
    let refused = ask(&mut tab, &shop, "confirm-clean", "");
    assert!(refused.lines.iter().any(|line| line.contains("not something the analysis lists")), "{:?}", refused.lines);
    assert!(shop.join("target/debug/app").exists());
}

#[test]
fn caches_in_the_user_folder_are_their_own_place() {
    let root = tempfile::tempdir().unwrap();
    let context = Context::at(root.path());
    let home = context.local.home.clone();
    for file in [".npm/_cacache/a", ".m2/repository/b", ".cache/unheard-of/c"] {
        old(&home.join(file));
    }
    let shop = project(root.path());
    let mut tab = Cleanup { trash: fake_trash, ..Cleanup::new(context) };
    let shown = ask(&mut tab, &shop, "home", "");
    let names =
        [("~/.cache/unheard-of", Some(false)), ("~/.m2/repository", Some(false)), ("~/.npm/_cacache", Some(true))];
    assert_eq!(checks(&shown), names);
    let nothing = ask(&mut tab, &shop, "none", "home");
    assert_eq!(checks(&nothing).iter().filter(|(_, on)| *on == Some(true)).count(), 0);
    assert!(nothing.footer[0].disabled);
    // 整處一起勾：認得的全選了標題才算勾著，再按一次全部不選；長條照最大的那一個
    assert_eq!(nothing.rows[0].checked, Some(false));
    assert_eq!(ask(&mut tab, &shop, "toggle", "home").rows[0].checked, Some(true));
    assert_eq!(ask(&mut tab, &shop, "toggle", "home").rows[0].checked, Some(false));
    assert!(nothing.rows.iter().filter_map(|one| one.meter).any(|part| part == 100));
    // 全部選也只選認得的
    let all = ask(&mut tab, &shop, "all", "home");
    assert_eq!(checks(&all), names);
    // 每個範圍各自留著結果
    assert_eq!(checks(&ask(&mut tab, &shop, "folder", "")).len(), 2);
    assert_eq!(checks(&ask(&mut tab, &shop, "home", "")), names);
}
