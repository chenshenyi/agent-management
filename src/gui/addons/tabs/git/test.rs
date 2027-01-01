//! Git 分頁 plugin 的測試。

use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use am_plugin::{Query, Response, TabRow};

use super::{Git, Part};
use crate::actions::Context;
use crate::actions::session;
use crate::actions::worktree::trace;
use crate::model::panel::{Command as Sent, Panel};

pub(super) fn git(directory: &Path, arguments: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(arguments)
        .current_dir(directory)
        .status()
        .unwrap();
    assert!(status.success(), "{arguments:?}");
}

/// 改動交的回答，與之後其他幾個功能各列了什麼
pub(super) struct Whole {
    changes: Response,
    pub(super) branches: Vec<TabRow>,
    pub(super) stashes: Vec<TabRow>,
    pub(super) history: Response,
}

impl Deref for Whole {
    type Target = Response;

    fn deref(&self) -> &Response {
        &self.changes
    }
}

pub(super) fn part(plugin: &mut Git, of: Part, directory: &Path, query: Query) -> Response {
    plugin.answer(of, &Query { directory: Some(directory.to_path_buf()), ..query }).unwrap()
}

pub(super) fn ask(
    plugin: &mut Git,
    directory: &Path,
    action: Option<&str>,
    item: Option<&str>,
    input: Option<&str>,
) -> Whole {
    let query = Query {
        action: action.map(str::to_owned),
        item: item.map(str::to_owned),
        input: input.map(str::to_owned),
        ..Query::default()
    };
    let changes = part(plugin, Part::Changes, directory, query);
    let mut other = |of| part(plugin, of, directory, Query::default());
    let (branches, stashes) = (other(Part::Branches).rows, other(Part::Stashes).rows);
    Whole { changes, branches, stashes, history: other(Part::History) }
}

fn ids(response: &Whole) -> Vec<&str> {
    response.rows.iter().map(|row| row.id.as_str()).collect()
}

/// 展開 commit 多一列「在哪一問期間做的」，點它請視窗打開那一問；清單本身不變長
#[test]
fn an_expanded_commit_tells_the_turn_it_was_made_in() {
    let root = tempfile::tempdir().unwrap();
    let directory = fs::canonicalize(root.path()).unwrap().join("repo");
    fs::create_dir_all(&directory).unwrap();
    git(&directory, &["init", "-q"]);
    git(&directory, &["commit", "-qm", "start", "--allow-empty"]);
    let context = Context::at(root.path());
    let made = session::create(&context, &directory, "talk", "").unwrap();
    trace::remember(&context, &directory, "HEAD", &made.id, 2);
    let panel = Panel::new(&context.local.state());
    let window = panel.claim().unwrap();
    let mut plugin = Git::new(context);

    let closed = ask(&mut plugin, &directory, None, None, None);
    assert!(closed.history.rows.iter().all(|row| !row.id.starts_with("trace:")));
    let commit = closed.history.rows.iter().find(|row| row.text == "start").unwrap().id.clone();
    let opened = ask(&mut plugin, &directory, None, Some(&commit), None);
    let line = opened.history.rows.iter().find(|row| row.id.starts_with("trace:")).unwrap();
    assert_eq!(line.text, "Made during turn 2 of “talk”");
    ask(&mut plugin, &directory, None, Some(&line.id), None);
    assert_eq!(panel.take().unwrap(), [Sent::Chat { session: made.id, turn: 2 }]);
    drop(window);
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
    assert_eq!((first.summary.as_str(), first.branches.len(), first.stashes.len()), ("2", 1, 0));
    assert_eq!(first.rows[1].tone, "git-modified");
    assert_eq!(first.rows[2].tone, "git-untracked");
    assert_eq!(first.rows[0].buttons[0].id, "stage");
    assert!(first.commands[0].disabled);
    assert!(first.lines[0].starts_with("Branch "));

    // 點檔案：請主程式看它的 diff；點標題：收合
    let diff = ask(&mut plugin, &directory, None, Some("f:unstaged:a.txt"), None);
    let shown = diff.show.clone().unwrap();
    assert_eq!((shown.path.as_str(), shown.diff, shown.staged), ("a.txt", true, false));
    assert!(diff.rows[1].selected);
    // 定時重讀不會把選取清掉
    let again = ask(&mut plugin, &directory, None, None, None);
    assert!(again.rows[1].selected && again.show.is_none());
    let closed = ask(&mut plugin, &directory, None, Some("h:unstaged"), None);
    assert_eq!(closed.rows[0].expanded, Some(false));
    assert_eq!(ids(&closed), ["h:unstaged"]);
    ask(&mut plugin, &directory, Some("open:unstaged"), None, None);

    // 暫存一個檔案：搬到已暫存；取消；整區暫存
    ask(&mut plugin, &directory, Some("set:message"), None, Some("還在寫"));
    let staged = ask(&mut plugin, &directory, Some("stage"), Some("f:unstaged:a.txt"), None);
    assert!(staged.reload && ids(&staged).contains(&"f:staged:a.txt"), "{:?}", ids(&staged));
    assert!(!staged.fields[0].replace && staged.fields[0].value == "還在寫", "staging keeps the message");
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
    let commit = history.history.rows.iter().find(|row| row.text == "兩個檔案").unwrap().id.clone();
    let opened = ask(&mut plugin, &directory, None, Some(&commit), None);
    assert_eq!(
        opened.show.clone().map(|one| (one.commit, one.diff)),
        Some((commit.trim_start_matches("c:").to_owned(), false))
    );
    assert!(opened.history.rows.iter().any(|row| row.id.starts_with("cf:") && row.depth == 1));

    // 條件記下來；不認得的動作是警告；不是 repo 只說一句話
    assert!(Git::new(Context::at(root.path())).saved.tree);
    assert_ne!(ask(&mut plugin, &directory, Some("nonsense"), None, None).message, "");
    let plain = root.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    assert_eq!(ask(&mut plugin, &plain, None, None, None).lines, ["This is not a git repo."]);
}

/// 推送、拉取在背景做，做完說一聲；停在一半的合併換成放棄的按鈕，按了先問
#[test]
fn pushing_and_pulling_run_in_the_background() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("repo");
    git(root.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(root.path(), &["clone", "-q", "origin.git", "repo"]);
    git(&directory, &["checkout", "-q", "-b", "main"]);
    git(&directory, &["config", "commit.gpgsign", "false"]);
    let commit = |text: &str| {
        fs::write(directory.join("a.txt"), text).unwrap();
        git(&directory, &["add", "."]);
        git(&directory, &["commit", "-qm", text]);
    };
    commit("one");
    let mut plugin = Git::new(Context::at(root.path()));
    let buttons = |response: &Whole| -> Vec<(String, bool)> {
        response.commands.iter().map(|one| (one.title.clone(), one.disabled)).collect()
    };
    let idle = |response: &Whole| -> Vec<String> {
        response.more.iter().map(|one| one.id.clone()).filter(|id| id == "push" || id == "pull").collect()
    };
    let settle = |tab: &mut Git, action: &str| {
        let mut found = ask(tab, &directory, Some(action), None, None);
        for _ in 0..400 {
            if !found.pending {
                break;
            }
            thread::sleep(Duration::from_millis(25));
            found = ask(tab, &directory, None, None, None);
        }
        assert!(!found.pending);
        found
    };

    ask(&mut plugin, &directory, Some("set:message"), None, Some("寫到一半"));
    // 還沒推送過：推送露在外面，拉取收在「⋯」
    let fresh = ask(&mut plugin, &directory, None, None, None);
    assert_eq!((buttons(&fresh).len(), idle(&fresh)), (2, vec!["pull".to_owned()]));
    let pushed = settle(&mut plugin, "push");
    assert_eq!((buttons(&pushed).len(), idle(&pushed).len()), (1, 2), "nothing to push or pull");
    assert_eq!((pushed.lines[1].as_str(), pushed.message.as_str()), ("Pushed main", ""));
    // 推送不會清掉寫到一半的訊息
    assert!(pushed.reload && !pushed.fields[0].replace);
    assert_eq!(pushed.fields[0].value, "寫到一半");
    commit("two");
    let ahead = ask(&mut plugin, &directory, None, None, None);
    assert_eq!(buttons(&ahead), [("Commit".to_owned(), true), ("Push ↑1".to_owned(), false)]);
    assert_eq!(idle(&ahead), ["pull"]);

    git(&directory, &["checkout", "-q", "-b", "other", "HEAD~1"]);
    commit("three");
    let conflicted = Command::new("git").args(["merge", "-q", "main"]).current_dir(&directory).output().unwrap();
    assert!(!conflicted.status.success());
    let halted = ask(&mut plugin, &directory, None, None, None);
    assert_eq!(buttons(&halted), [("Commit".to_owned(), true), ("Abort merge…".to_owned(), false)]);
    let asked = ask(&mut plugin, &directory, Some("ask-abort"), None, None);
    assert_eq!(asked.changes.confirm.map(|one| one.action), Some("abort".to_owned()));
    let back = settle(&mut plugin, "abort");
    assert_eq!((back.commands.len(), ids(&back)), (2, vec![""]));

    // cherry-pick 有衝突也停在那裡，這裡就能放棄
    let theirs = am_git::commit_of(&directory, "main").unwrap();
    let stopped = finish(&mut plugin, &directory, ("cherry-pick", &format!("c:{theirs}"), ""));
    let shown = [("Continue cherry-pick".to_owned(), false), ("Abort cherry-pick…".to_owned(), false)];
    assert_eq!(buttons(&stopped), shown, "{}", stopped.message);
    settle(&mut plugin, "abort");
    assert_eq!(fs::read_to_string(directory.join("a.txt")).unwrap(), "three");
}

/// 做完背景的事再回來
fn finish(plugin: &mut Git, directory: &Path, (action, item, input): (&str, &str, &str)) -> Whole {
    let item = Some(item).filter(|one| !one.is_empty());
    let mut found = ask(plugin, directory, Some(action), item, Some(input));
    for _ in 0..400 {
        if !found.pending {
            break;
        }
        thread::sleep(Duration::from_millis(25));
        found = ask(plugin, directory, None, None, None);
    }
    assert!(!found.pending);
    found
}

fn repository(root: &Path) -> PathBuf {
    let directory = root.join("repo");
    fs::create_dir_all(directory.join("src")).unwrap();
    let directory = fs::canonicalize(directory).unwrap();
    git(&directory, &["init", "-q", "-b", "main"]);
    git(&directory, &["config", "user.name", "t"]);
    git(&directory, &["config", "user.email", "t@example.com"]);
    git(&directory, &["config", "commit.gpgsign", "false"]);
    fs::write(directory.join("a.txt"), "one").unwrap();
    git(&directory, &["add", "."]);
    git(&directory, &["commit", "-qm", "start"]);
    directory
}

fn row<'found>(found: &'found Whole, text: &str) -> &'found TabRow {
    found.branches.iter().chain(&found.history.rows).chain(&found.rows).find(|one| one.text == text).unwrap()
}

/// 分支與收起來的改動平常收著；新增、切換、收起來、放回來、刪除
#[test]
fn branches_and_stashes_are_managed_from_the_tab() {
    let root = tempfile::tempdir().unwrap();
    let directory = repository(root.path());
    let mut plugin = Git::new(Context::at(root.path()));
    let first = ask(&mut plugin, &directory, None, None, None);
    assert_eq!((first.branches[0].text.as_str(), first.branches[0].tone.as_str()), ("main", "accent"));

    let named = ask(&mut plugin, &directory, Some("new-branch"), None, None).changes.prompt.unwrap();
    assert_eq!(named.action, "create");
    let made = finish(&mut plugin, &directory, (&named.action, &named.item, "work"));
    assert!(made.lines.iter().any(|line| line == "Created work and switched to it"), "{:?}", made.lines);
    assert!(made.lines[0].contains("work") && row(&made, "work").menu.iter().all(|one| one.id != "delete-branch"));

    // 收起來：未追蹤的也帶走；放回來之後那一份就不在清單裡
    fs::write(directory.join("new.txt"), "new").unwrap();
    let asked = ask(&mut plugin, &directory, Some("ask-stash"), None, None).changes.prompt.unwrap();
    let stashed = finish(&mut plugin, &directory, (&asked.action, &asked.item, &asked.value));
    assert!(ids(&stashed) == [""] && !directory.join("new.txt").exists());
    let stash = stashed.stashes.iter().find(|one| one.id.starts_with("s:")).unwrap();
    assert!(stash.text.contains("Work in progress"));
    let stash = stash.id.clone();
    assert!(ask(&mut plugin, &directory, None, Some(&stash), None).show.is_some());
    let back = finish(&mut plugin, &directory, ("pop", &stash, ""));
    assert!(directory.join("new.txt").exists() && back.stashes.iter().all(|one| one.id.is_empty()));

    // 從清單挑、從那一列切換是同一件事；刪除先問，沒合併的有警告
    git(&directory, &["add", "."]);
    git(&directory, &["commit", "-qm", "new"]);
    let choose = ask(&mut plugin, &directory, Some("switch-to"), None, None).changes.choose.unwrap();
    assert_eq!(choose.options.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["main"]);
    finish(&mut plugin, &directory, (&choose.action, "", "main"));
    let delete = ask(&mut plugin, &directory, Some("delete-branch"), Some("b:work"), None).changes.confirm.unwrap();
    assert!(delete.warning.contains("not been merged"));
    let merge = ask(&mut plugin, &directory, Some("merge"), Some("b:work"), None).changes.confirm.unwrap();
    assert!(merge.text.contains("would not conflict"), "{}", merge.text);
    let merged = finish(&mut plugin, &directory, (&merge.action, &merge.item, ""));
    assert!(merged.lines.iter().any(|line| line == "Merged work into main"), "{:?}", merged.lines);
    let calm = ask(&mut plugin, &directory, Some("delete-branch"), Some("b:work"), None).changes.confirm.unwrap();
    assert_eq!(calm.warning, "");
    let deleted = finish(&mut plugin, &directory, (&calm.action, &calm.item, ""));
    assert!(deleted.branches.iter().all(|one| one.id != "b:work"));
}

/// 收回、修改最後一個 commit；相反的 commit；捨棄只列還沒暫存的
#[test]
fn commits_can_be_taken_back_and_changes_discarded() {
    let root = tempfile::tempdir().unwrap();
    let directory = repository(root.path());
    fs::write(directory.join("a.txt"), "two").unwrap();
    git(&directory, &["commit", "-qam", "second"]);
    let mut plugin = Git::new(Context::at(root.path()));
    let undo = ask(&mut plugin, &directory, Some("undo"), None, None).changes.confirm.unwrap();
    let undone = ask(&mut plugin, &directory, Some(&undo.action), None, None);
    assert!(undone.fields[0].replace && undone.fields[0].value == "second" && undone.reload);
    assert_eq!(ids(&undone), ["h:staged", "f:staged:a.txt"]);
    // 併進前一個 commit，訊息換成框裡的
    ask(&mut plugin, &directory, Some("set:message"), None, Some("both"));
    let amend = ask(&mut plugin, &directory, Some("amend"), None, None).changes.confirm.unwrap();
    assert!(amend.text.contains("the one you typed"));
    let amended = ask(&mut plugin, &directory, Some(&amend.action), None, None);
    assert!(amended.message.is_empty() && amended.fields[0].value.is_empty(), "{}", amended.message);
    let subjects = |found: &Whole| -> Vec<String> {
        found.history.rows.iter().filter(|one| one.id.starts_with("c:")).map(|one| one.text.clone()).collect()
    };
    assert_eq!(subjects(&amended), ["both"]);

    fs::write(directory.join("b.txt"), "b").unwrap();
    git(&directory, &["add", "."]);
    git(&directory, &["commit", "-qm", "third"]);
    let listed = ask(&mut plugin, &directory, None, None, None);
    let third = row(&listed, "third").id.clone();
    let reverted = finish(&mut plugin, &directory, ("revert", &third, ""));
    assert!(!directory.join("b.txt").exists() && subjects(&reverted)[0].starts_with("Revert"));

    fs::write(directory.join("a.txt"), "staged").unwrap();
    git(&directory, &["add", "."]);
    fs::write(directory.join("a.txt"), "later").unwrap();
    fs::write(directory.join("src/c.txt"), "c").unwrap();
    let changed = ask(&mut plugin, &directory, None, None, None);
    let offers = |id: &str| {
        let one = changed.rows.iter().find(|one| one.id == id).unwrap();
        one.menu.iter().any(|action| action.id == "discard")
    };
    assert!(offers("h:unstaged") && offers("f:unstaged:a.txt") && !offers("h:staged") && !offers("f:staged:a.txt"));
    let all = ask(&mut plugin, &directory, Some("discard"), Some("h:unstaged"), None).changes.confirm.unwrap();
    assert!(all.text.contains("2 files") && all.text.contains("src/c.txt"));
    assert_eq!(fs::read_to_string(directory.join("a.txt")).unwrap(), "later", "nothing happens before confirming");
}

/// 改名的對話框預填現在的名稱；推上去過的要說只改本機的
#[test]
fn a_branch_is_renamed_from_its_menu() {
    let root = tempfile::tempdir().unwrap();
    let directory = repository(root.path());
    git(&directory, &["branch", "spare"]);
    let mut plugin = Git::new(Context::at(root.path()));
    let opened = ask(&mut plugin, &directory, None, None, None);
    assert!(row(&opened, "spare").menu.iter().any(|one| one.id == "rename-branch"));
    let asked = ask(&mut plugin, &directory, Some("rename-branch"), Some("b:spare"), None).changes.prompt.unwrap();
    assert_eq!((asked.title.as_str(), asked.value.as_str()), ("Rename spare", "spare"));
    let refused = finish(&mut plugin, &directory, (&asked.action, &asked.item, "main"));
    assert!(refused.message.contains("already a branch"), "{}", refused.message);
    let renamed = finish(&mut plugin, &directory, (&asked.action, &asked.item, "kept"));
    assert!(renamed.lines.iter().any(|line| line == "Renamed spare to kept"), "{:?}", renamed.lines);
    assert!(renamed.branches.iter().any(|one| one.text == "kept"));
    // 側欄靠它知道要重掃
    assert!(Context::at(root.path()).local.workspace_file().is_file());
}

/// 以前每一區一個標題時存的檔案：列表的看法照舊（收合與比例由 `former` 帶到新的排法）
#[test]
fn a_file_saved_with_areas_keeps_the_view() {
    let root = tempfile::tempdir().unwrap();
    let directory = repository(root.path());
    let state = Context::at(root.path()).local.state();
    fs::create_dir_all(&state).unwrap();
    let old = r#"{"tree":true,"closed":["history","unstaged"],"opened":["branches"],"split":55,"all_branches":true}"#;
    fs::write(state.join("git-tab.json"), old).unwrap();
    fs::write(directory.join("a.txt"), "two").unwrap();
    let mut plugin = Git::new(Context::at(root.path()));
    assert_eq!(ids(&ask(&mut plugin, &directory, None, None, None)), ["h:unstaged"]);
    let saved = &plugin.saved;
    assert!(saved.tree && saved.all_branches);
}

/// 在分支那裡開始的推送，進行中與結果寫在分支那裡；改動也看得到做完之後的樣子
#[test]
fn what_runs_in_the_background_is_told_where_it_was_started() {
    let root = tempfile::tempdir().unwrap();
    let directory = repository(root.path());
    git(&directory, &["branch", "spare"]);
    let mut plugin = Git::new(Context::at(root.path()));
    let query = |action: &str, item: &str| Query {
        action: Some(action.to_owned()),
        item: Some(item.to_owned()),
        ..Query::default()
    };
    let mut found = part(&mut plugin, Part::Branches, &directory, query("switch", "b:spare"));
    for _ in 0..400 {
        let changes = part(&mut plugin, Part::Changes, &directory, Query::default());
        assert_eq!((changes.lines.len(), changes.pending), (1, false), "{:?}", changes.lines);
        if !found.pending {
            break;
        }
        thread::sleep(Duration::from_millis(25));
        found = part(&mut plugin, Part::Branches, &directory, Query::default());
    }
    assert!(found.reload && found.lines.iter().any(|line| line.contains("spare")), "{:?}", found.lines);
    assert!(part(&mut plugin, Part::Changes, &directory, Query::default()).lines[0].contains("spare"));
}
