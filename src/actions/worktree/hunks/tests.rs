use std::fs;
use std::path::PathBuf;
use std::process::Command;

use super::apply;
use crate::actions::inspect::{self, Target};
use am_git::changes::hunks;

struct Repo {
    _root: tempfile::TempDir,
    top: PathBuf,
}

impl Repo {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let repo = Self { _root: root, top };
        repo.git(&["init", "-q"]);
        // 使用者的全域設定不能影響結果
        for (name, value) in [("user.name", "t"), ("user.email", "t@t"), ("core.autocrlf", "false")] {
            repo.git(&["config", name, value]);
        }
        repo
    }

    fn git(&self, args: &[&str]) -> Vec<u8> {
        let output = Command::new("git").arg("-C").arg(&self.top).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        output.stdout
    }

    fn write(&self, name: &str, content: &str) {
        fs::write(self.top.join(name), content).unwrap();
    }

    fn commit(&self, name: &str, content: &str) {
        self.write(name, content);
        self.git(&["add", "--", name]);
        self.git(&["commit", "-qm", name]);
    }

    fn index(&self, name: &str) -> String {
        String::from_utf8(self.git(&["show", &format!(":{name}")])).unwrap()
    }

    fn target(&self) -> Target {
        Target::open(&self.top).unwrap()
    }

    fn apply(&self, name: &str, staged: bool, numbers: &[usize]) {
        apply(&self.target(), name, staged, numbers, None).unwrap();
    }

    fn refused(&self, name: &str, numbers: &[usize], seen: Option<&[Vec<u8>]>) -> String {
        apply(&self.target(), name, false, numbers, seen).unwrap_err().to_string()
    }

    fn seen(&self, name: &str) -> Vec<Vec<u8>> {
        hunks::split(&inspect::diff_bytes(&self.target(), name, false).unwrap()).unwrap().hunks
    }
}

/// 好幾段長得一模一樣：行號算錯就會套到別處
fn repeated() -> String {
    "start\nx\nx\nx\nvalue = 1\nx\nx\nx\nend\n".repeat(4)
}

/// 第幾個區塊（從 0 起）的 `value = 1` 換成 `with`
fn changed(text: &str, block: usize, with: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().enumerate().filter(|(_, line)| **line == "value = 1").nth(block).unwrap().0;
    let mut lines: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
    lines[at] = with.to_owned();
    format!("{}\n", lines.join("\n"))
}

#[test]
fn a_later_hunk_lands_in_its_own_place_both_ways() {
    let repo = Repo::new();
    let before = repeated();
    repo.commit("a.txt", &before);
    // 第一段多了六行，後面幾段的行號跟著移
    let grown = changed(&before, 0, "one\ntwo\nthree\nfour\nfive\nsix\nseven");
    let after = changed(&grown, 1, "value = 3");
    repo.write("a.txt", &after);
    assert_eq!(repo.seen("a.txt").len(), 2);

    repo.apply("a.txt", false, &[2]);
    let third = changed(&before, 2, "value = 3");
    assert_ne!(third, before);
    // `grown` 換掉了第一個區塊的 `value = 1`，所以第二段改的是原本的第三個區塊
    assert_eq!(repo.index("a.txt"), third);

    // 兩段都暫存後只取消後面那一段，前面的留著
    repo.apply("a.txt", false, &[1]);
    assert_eq!(repo.index("a.txt"), after);
    repo.apply("a.txt", true, &[2]);
    assert_eq!(repo.index("a.txt"), changed(&before, 0, "one\ntwo\nthree\nfour\nfive\nsix\nseven"));
    repo.apply("a.txt", true, &[1]);
    assert_eq!(repo.index("a.txt"), before);
}

#[test]
fn several_hunks_are_read_once_and_applied_together() {
    let repo = Repo::new();
    let before = repeated();
    repo.commit("a.txt", &before);
    let after = changed(&changed(&changed(&before, 0, "a\nb"), 0, "c"), 1, "d");
    repo.write("a.txt", &after);
    assert_eq!(repo.seen("a.txt").len(), 3);
    repo.apply("a.txt", false, &[1, 3]);
    let staged = repo.index("a.txt");
    assert!(staged.contains("a\nb\n") && !staged.contains("\nc\n") && staged.contains("\nd\n"), "{staged}");
}

#[test]
fn crlf_and_a_missing_final_newline_go_through_unchanged() {
    for (name, before, after) in [
        ("crlf.txt", "a\r\nb\r\nc\r\n", "a\r\nB\r\nc\r\n"),
        ("end.txt", "a\nb", "a\nB"),
        ("gains.txt", "a\nb", "a\nb\n"),
        ("loses.txt", "a\nb\n", "a\nb"),
        ("a b.txt", "a\n", "b\n"),
    ] {
        let repo = Repo::new();
        repo.commit(name, before);
        repo.write(name, after);
        repo.apply(name, false, &[1]);
        assert_eq!(repo.index(name), after, "{name}");
        repo.apply(name, true, &[1]);
        assert_eq!(repo.index(name), before, "{name}");
    }
}

#[test]
fn new_and_deleted_files_are_one_hunk_handled_as_a_whole() {
    let repo = Repo::new();
    repo.commit("gone.txt", "old\n");
    repo.write("new.txt", "one\ntwo");
    fs::remove_file(repo.top.join("gone.txt")).unwrap();
    let listed = || String::from_utf8(repo.git(&["status", "--porcelain"])).unwrap();
    repo.apply("new.txt", false, &[1]);
    repo.apply("gone.txt", false, &[1]);
    assert_eq!(listed(), "D  gone.txt\nA  new.txt\n");
    repo.apply("new.txt", true, &[1]);
    repo.apply("gone.txt", true, &[1]);
    assert_eq!(listed(), " D gone.txt\n?? new.txt\n");
}

#[test]
fn a_hunk_of_a_renamed_file_keeps_the_rename() {
    let repo = Repo::new();
    let before = repeated();
    repo.commit("old.txt", &before);
    repo.git(&["mv", "old.txt", "new.txt"]);
    let after = changed(&before, 2, "value = 9");
    repo.write("new.txt", &after);
    repo.apply("new.txt", false, &[1]);
    assert_eq!(repo.index("new.txt"), after);
    // 已暫存的 diff 是改名加一段內容：取消那一段只還原內容
    repo.apply("new.txt", true, &[1]);
    assert_eq!(repo.index("new.txt"), before);
    assert_eq!(repo.git(&["ls-files"]), b"new.txt\n");
}

#[test]
fn refuses_what_changed_after_it_was_seen_and_what_is_not_there() {
    let repo = Repo::new();
    repo.commit("a.txt", "a\nb\nc\n");
    repo.write("a.txt", "a\nB\nc\n");
    let seen = repo.seen("a.txt");
    repo.write("a.txt", "a\nother\nc\n");
    assert!(repo.refused("a.txt", &[1], Some(&seen)).contains("changed since you looked"));
    assert!(repo.refused("a.txt", &[2], None).contains("no hunk 2"));
    assert!(repo.refused("a.txt", &[0], None).contains("no hunk 0"));
    assert!(repo.refused("none.txt", &[1], None).contains("one hunk at a time"));
    assert_eq!(repo.index("a.txt"), "a\nb\nc\n");
    // 改動整個沒了
    repo.write("a.txt", "a\nb\nc\n");
    assert!(repo.refused("a.txt", &[1], Some(&seen)).contains("changed since you looked"));
}

#[test]
fn user_settings_do_not_change_how_hunks_are_cut() {
    let repo = Repo::new();
    repo.commit("a.txt", &repeated());
    for (name, value) in [("diff.context", "0"), ("diff.noprefix", "true"), ("diff.interHunkContext", "50")] {
        repo.git(&["config", name, value]);
    }
    repo.write("a.txt", &changed(&changed(&repeated(), 0, "p"), 0, "q"));
    assert_eq!(repo.seen("a.txt").len(), 2);
    repo.apply("a.txt", false, &[2]);
    assert!(repo.index("a.txt").contains("\nq\n"));
}
