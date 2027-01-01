//! 推送、拉取與起草 MR 的端到端測試：remote 是本機的 bare repo，claude 是假的腳本。

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use tempfile::TempDir;

use super::end_to_end::{command, json, run};

fn git(directory: &Path, arguments: &[&str]) -> String {
    let done = Command::new("git").arg("-C").arg(directory).args(arguments).output().unwrap();
    assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

fn save(directory: &Path, name: &str, text: &str) {
    fs::write(directory.join(name), text).unwrap();
    git(directory, &["add", "."]);
    git(directory, &["commit", "-q", "-m", &format!("改 {name}")]);
}

/// 一個 bare 的 remote 與兩份 clone
fn stage(root: &Path) -> (PathBuf, PathBuf) {
    git(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    let clone = |name: &str| {
        git(root, &["clone", "-q", "origin.git", name]);
        let directory = root.join(name);
        for (key, value) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
            git(&directory, &["config", key, value]);
        }
        directory
    };
    let one = clone("one");
    git(&one, &["checkout", "-q", "-b", "main"]);
    save(&one, "a.txt", "one\n");
    git(&one, &["push", "-q", "-u", "origin", "main"]);
    (one, clone("two"))
}

fn script(folder: &Path, name: &str, body: &str) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    let file = folder.join(name);
    fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    file
}

fn failure(root: &Path, arguments: &[&str]) -> String {
    let done = run(root, arguments);
    assert!(!done.status.success(), "{arguments:?} should fail");
    String::from_utf8_lossy(&done.stderr).into_owned()
}

#[test]
fn pushing_never_overwrites_and_pulling_stops_at_conflicts() {
    let temporary = TempDir::new().unwrap();
    let root = temporary.path();
    let (one, two) = stage(root);
    let (first, second) = (one.to_str().unwrap(), two.to_str().unwrap());
    let tip = |place: &Path| git(place, &["rev-parse", "main"]);

    save(&one, "a.txt", "first\n");
    json(root, &["git", "push", "--dir", first, "--json"]);
    assert_eq!(tip(&one), tip(&root.join("origin.git")));

    // 另一邊沒拉就推：被拒絕、說得出原因，remote 不變
    save(&two, "a.txt", "second\n");
    let refused = failure(root, &["git", "push", "--dir", second]);
    assert!(refused.contains("rejected"), "{refused}");
    assert_eq!(tip(&one), tip(&root.join("origin.git")));

    // 有衝突：停在那裡，不能再拉一次；放棄就回到原本
    let before = tip(&two);
    assert!(failure(root, &["git", "pull", "--dir", second]).contains("conflicts"));
    assert!(fs::read_to_string(two.join("a.txt")).unwrap().contains("<<<<<<<"));
    assert!(failure(root, &["git", "pull", "--dir", second]).contains("unfinished"));
    json(root, &["git", "pull", "--abort", "--dir", second, "--json"]);
    assert_eq!((tip(&two), fs::read_to_string(two.join("a.txt")).unwrap()), (before, "second\n".to_owned()));
    failure(root, &["git", "pull", "--abort", "--dir", second]);

    // 照設定用 rebase：解好、暫存之後接著做完，就推得上去
    git(&two, &["config", "pull.rebase", "true"]);
    failure(root, &["git", "pull", "--dir", second]);
    fs::write(two.join("a.txt"), "both\n").unwrap();
    git(&two, &["add", "."]);
    json(root, &["git", "pull", "--continue", "--dir", second, "--json"]);
    json(root, &["git", "push", "--dir", second, "--json"]);
    let pulled = json(root, &["git", "pull", "--dir", first, "--json"]);
    assert_eq!(pulled["message"], "Pulled");
    assert_eq!(fs::read_to_string(one.join("a.txt")).unwrap(), "both\n");
    assert_eq!(json(root, &["git", "pull", "--dir", first, "--json"])["message"], "Already up to date");
}

#[test]
fn a_new_branch_is_pushed_under_its_own_name() {
    let temporary = TempDir::new().unwrap();
    let root = temporary.path();
    let (one, _) = stage(root);
    let first = one.to_str().unwrap();
    let remote = root.join("origin.git");
    let main = git(&remote, &["rev-parse", "main"]);

    // 從 origin/main 開出來的分支上游是 main：不能推到 main 上
    git(&one, &["checkout", "-q", "-b", "feat", "--track", "origin/main"]);
    save(&one, "b.txt", "b");
    json(root, &["git", "push", "--dir", first, "--json"]);
    assert_eq!(git(&remote, &["rev-parse", "main"]), main);
    assert_eq!(git(&remote, &["rev-parse", "feat"]), git(&one, &["rev-parse", "feat"]));

    // 沒有上游的：還沒推過不能拉，推的時候順便設好
    git(&one, &["checkout", "-q", "--no-track", "-b", "fresh"]);
    assert!(failure(root, &["git", "pull", "--dir", first]).contains("push it first"));
    json(root, &["git", "push", "--dir", first, "--json"]);
    assert_eq!(git(&one, &["rev-parse", "--abbrev-ref", "fresh@{u}"]), "origin/fresh");

    git(&one, &["checkout", "-q", "--detach"]);
    assert!(failure(root, &["git", "push", "--dir", first]).contains("No branch"));
}

#[test]
fn a_drafted_merge_request_waits_for_approval() {
    let temporary = TempDir::new().unwrap();
    let root = temporary.path();
    let (one, _) = stage(root);
    let first = one.to_str().unwrap();
    // 收到的內容留下來給測試看
    let asked = root.join("asked");
    let program =
        script(root, "claude-fake", &format!("cat > '{}'\nprintf '加上 b\\n\\n- 新增檔案\\n'", asked.display()));
    assert!(run(root, &["config", "set", "claude.program", program.to_str().unwrap()]).status.success());

    assert!(failure(root, &["github", "draft", "--dir", first]).contains("default branch"));
    git(&one, &["checkout", "-q", "-b", "feat"]);
    assert!(failure(root, &["github", "draft", "--dir", first]).contains("no commits"));
    save(&one, "b.txt", "新的內容\n");
    let made = json(root, &["github", "draft", "--dir", first, "--json"]);
    assert_eq!((&made["title"], &made["body"]), (&"加上 b".into(), &"- 新增檔案".into()), "{made}");
    let asked = fs::read_to_string(asked).unwrap();
    assert!(asked.contains("改 b.txt") && asked.contains("+新的內容"), "{asked}");

    // 只是放進核可：remote 上還沒有這個分支；同一個分支不重複起草
    let waiting = json(root, &["approval", "list", "--dir", first, "--json"]);
    let item = &waiting.as_array().unwrap()[0];
    let content = &item["content"];
    assert_eq!((&content["branch"], &content["base"]), (&"feat".into(), &"main".into()), "{item}");
    assert_eq!(item["kind"], "github:pr");
    assert_eq!(git(&root.join("origin.git"), &["branch", "--list", "feat"]), "");
    assert!(failure(root, &["github", "draft", "--dir", first]).contains("already waiting"));
}

/// 假的 `gh`：一個有失敗檢查與一串留言的 MR
const GH: &str = r#"case "$1 $2" in
"pr list"|"issue list"|"search prs"|"api --method=GET") echo '[]';;
"pr view") echo '{"number":3,"title":"t","state":"OPEN","url":"https://x/3","statusCheckRollup":[{"name":"test","conclusion":"FAILURE","detailsUrl":"https://github.com/o/r/actions/runs/1/job/22"}]}';;
"api graphql") case "$*" in *count=*) echo '{"data":{"repository":{"pullRequests":{"totalCount":0,"nodes":[]}}}}'; exit;; esac
echo '{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[{"isResolved":false,"path":"a.txt","line":1,"comments":{"nodes":[{"author":{"login":"mei"},"body":"漏了一行","url":"https://x/c"}]}}]}}}}}';;
"run view") [ "$4" = 22 ] && printf 'test\tRun\t2026-12-21T04:21:29.0727298Z assertion failed\ntest\tRun\t2026-12-21T04:21:29.0727298Z ##[error]exit 1\n';;
*) exit 1;;
esac"#;

#[test]
fn failed_checks_and_comments_are_handed_to_a_session() {
    let temporary = TempDir::new().unwrap();
    let root = temporary.path();
    let (one, _) = stage(root);
    git(&one, &["remote", "set-url", "origin", "https://github.com/o/r.git"]);
    script(&root.join("bin"), "gh", GH);
    let told = root.join("told");
    let claude = format!(
        "case \"$1\" in agents) echo '[]'; exit 0;; --help|--version) exit 0;; esac\ncat >> '{}'\necho '{{\"type\":\"result\",\"is_error\":false,\"result\":\"ok\"}}'",
        told.display()
    );
    let program = script(root, "claude-fake", &claude);
    assert!(run(root, &["config", "set", "claude.program", program.to_str().unwrap()]).status.success());
    let path = format!("{}:{}", root.join("bin").display(), env::var("PATH").unwrap());
    let send = |arguments: &[&str], expected: &str| {
        let done = command(root).arg("github").args(arguments).current_dir(&one).env("PATH", &path).output().unwrap();
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        for _ in 0..200 {
            if fs::read_to_string(&told).is_ok_and(|text| text.contains(expected)) {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("{expected} was not sent: {:?}", fs::read_to_string(&told));
    };
    send(&["send", "checks"], "assertion failed\n##[error]exit 1\n```");
    // 同一個 session 接著收到留言
    send(&["send", "comments", "--only", "https://x/c"], "## a.txt:1 · mei\nhttps://x/c\n\n```\n漏了一行\n```");
    assert_eq!(json(root, &["list", "--json"]).as_array().unwrap().len(), 1);
}

#[test]
fn a_merge_request_written_by_hand_is_opened_only_after_approval() {
    let temporary = TempDir::new().unwrap();
    let root = temporary.path();
    let (one, _) = stage(root);
    // 還沒準備好時 `pr create` 失敗；別的查詢都說沒有
    let gh = format!(
        "cd '{}'\ncase \"$1 $2\" in\n\"pr create\") echo \"$* <$(cat)>\" >> sent; [ -e ready ] || {{ echo 'no permission' >&2; exit 1; }}; echo https://github.com/o/r/pull/9;;\n\"pr list\") cat opened 2>/dev/null || echo '[]';;\n*) echo '[]';;\nesac",
        root.display()
    );
    script(&root.join("bin"), "gh", &gh);
    let path = format!("{}:{}", root.join("bin").display(), env::var("PATH").unwrap());
    let github = |arguments: &[&str]| {
        let done = command(root).args(arguments).current_dir(&one).env("PATH", &path).output().unwrap();
        let text = if done.status.success() { &done.stdout } else { &done.stderr };
        (done.status.success(), String::from_utf8_lossy(text).into_owned())
    };
    let create = |extra: &[&str]| github(&[&["github", "create", "--title", "加上 b"], extra].concat());
    assert!(create(&[]).1.contains("default branch"));
    git(&one, &["checkout", "-q", "-b", "feat"]);
    assert!(create(&[]).1.contains("no commits"));
    save(&one, "b.txt", "b\n");
    assert!(create(&["--base", "feat"]).1.contains("itself"));
    assert!(create(&["--base", "a b"]).1.contains("not a branch name"));

    let (made, card) = create(&["--body", "為什麼", "--draft", "--json"]);
    assert!(made, "{card}");
    let card: serde_json::Value = serde_json::from_str(&card).unwrap();
    assert_eq!(card["kind"], "github:pr");
    assert!(create(&[]).1.contains("already waiting"));
    let there = || git(&root.join("origin.git"), &["branch", "--list", "feat"]);
    assert!(there().is_empty() && !root.join("sent").exists(), "nothing leaves before it is approved");

    // 等核可的時候別處已經開了一樣的：不推，免得新的 commit 跑進那一個 MR
    let approve = || github(&["approval", "approve", card["id"].as_str().unwrap()]);
    let opened = |base: &str| {
        let listed = serde_json::json!([{"number": 3, "state": "OPEN", "url": "https://github.com/o/r/pull/3", "baseRefName": base}]);
        fs::write(root.join("opened"), listed.to_string()).unwrap();
    };
    opened("main");
    let second = approve().1;
    assert!(second.contains("already has an MR: https://github.com/o/r/pull/3"), "{second}");
    assert!(there().is_empty() && !root.join("sent").exists(), "nothing is pushed");

    // 合併進別的分支的不算。推上去了但開不成：說出來，再核可一次就好
    opened("release");
    let refused = approve().1;
    assert!(refused.contains("no permission") && refused.contains("already pushed"), "{refused}");
    assert_ne!(there(), "");
    fs::write(root.join("ready"), "").unwrap();
    assert!(approve().0);
    let sent = fs::read_to_string(root.join("sent")).unwrap();
    let wanted = "pr create --body-file=- --title=加上 b --head=feat --base=main --draft <為什麼>";
    assert_eq!(sent.lines().collect::<Vec<_>>(), [wanted, wanted]);
}
