//! plugin 的端到端測試。這一檔試各種移除的組合：移除掉的命令要拒絕，留著的要跟全部都在時一模一樣。

mod language;
mod market;
mod prebuilt;
pub mod scan;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::thread;

use tempfile::TempDir;

use super::end_to_end::{command, json, run};
use scan::commit;

/// 每個 plugin 一個只讀、不連網、結果固定的命令，與它要用到的 plugin。`{dir}` 是測試用的 repo。
/// 視窗沒開時 `ui`、`web`、`cookies` 命令也拒絕，但原因不同，一樣分得出來
const PROBES: [(&[&str], &str); 63] = [
    (&[], "tree"),
    (&[], "list"),
    (&[], "root list"),
    (&[], "tree --filter api"),
    (&[], "show {session}"),
    (&[], "queue {session}"),
    (&[], "config list"),
    (&["todo"], "todo list --dir {dir}"),
    (&["comments"], "comment list --dir {dir}"),
    (&["comments", "approval"], "comment review --dir {dir}"),
    (&["comments", "ai-review"], "comment ai status --dir {dir}"),
    (&["quick"], "quick list --dir {dir}"),
    (&["cleanup"], "cleanup --dir {dir}"),
    (&["bookmarks"], "bookmark list --dir {dir}"),
    (&["webview"], "web show"),
    (&["terminal"], "shell list"),
    (&["webview", "safari-cookies"], "cookies import a.example"),
    (&["approval"], "approval list --dir {dir}"),
    // 少了標題一定拒絕，什麼都不寫
    (&["approval", "acceptance"], "approval add acceptance:other --dir {dir}"),
    (&["attention"], "waiting"),
    // 這個 worktree 沒有裝置：不必跑任何工具就拒絕
    (&["ios-simulator"], "device shutdown --platform ios --dir {dir}"),
    (&["android-emulator"], "device shutdown --platform android --dir {dir}"),
    (&["files"], "files {dir}"),
    (&["text-edit"], "ui edit"),
    (&["csv"], "csv show {missing}/t.csv"),
    (&["database"], "db tables {missing}/t.db"),
    (&["search"], "search one --dir {dir}"),
    (&["git"], "git status --dir {dir}"),
    (&["blame"], "git blame a.txt --dir {dir}"),
    (&["commit-trace"], "git trace HEAD --dir {dir}"),
    (&["blame", "files"], "ui file-history a.txt --dir {dir}"),
    (&["git", "ai-commit"], "git message --dir {dir}"),
    (&["github"], "github mr --dir {missing}"),
    (&["mr"], "mr board --dir {missing}"),
    (&["issue"], "issue list --dir {missing}"),
    (&["pipeline"], "pipeline list --dir {missing}"),
    (&["milestone"], "milestone list --dir {missing}"),
    (&["tag"], "tag list --dir {dir}"),
    (&["review"], "review list --dir {dir}"),
    (&["gitlab"], "gitlab mr --dir {missing}"),
    (&["jump"], "jump api"),
    (&["chats"], "chats nothing-says-this"),
    (&["past"], "history --dir {dir}"),
    (&["snapshots"], "snapshots {session}"),
    (&["context"], "context {session}"),
    (&["goal"], "goal {session}"),
    (&["branch"], "branch {session}"),
    (&["export"], "export {session}"),
    (&["tasks"], "tasks {session}"),
    (&["allowed"], "allowed list"),
    (&["worktree-clean"], "worktree clean --dir {dir}"),
    (&["aside"], "aside {session} why"),
    (&["memory"], "memory list --dir {dir}"),
    (&["claude-code"], "claude disabled"),
    (&["turns"], "show {session} --turns"),
    (&["theme"], "theme list"),
    (&["locale"], "language list"),
    (&["highlight"], "ui scan-languages"),
    (&["pick"], "ui pick"),
    (&["usage"], "ui usage"),
    (&["quote"], "ui compose hello"),
    (&["heavy"], "heavy list"),
    (&["completion"], "commands --dir {missing}"),
];
/// 只在視窗裡、沒有命令的
const WINDOW_ONLY: [&str; 4] = ["jj", "markdown", "markdown-preview", "notify"];
/// 總覽裡唯一的一項是核可的：核可被移除就是空的，不是壞掉
const OVERVIEW: (&str, &str) = ("waiting", "approval");
const RANDOM: usize = 24;
const WORKERS: usize = 8;

/// 可移除的內建 plugin → 它依賴的
type Catalog = BTreeMap<String, Vec<String>>;
/// 一個命令的結果：結束碼與印出的字
type Answer = (Option<i32>, String);

struct Stage {
    root: TempDir,
    session: String,
}

impl Stage {
    /// 每個 plugin 都有一點自己的資料
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        let repository = root.path().join("api");
        fs::create_dir_all(&repository).unwrap();
        fs::write(repository.join("a.txt"), "one\ntwo\n").unwrap();
        commit(&repository);
        let at = repository.to_str().unwrap();
        for arguments in [
            &["root", "add", at][..],
            &["todo", "add", "write tests", "--dir", at],
            &["bookmark", "add", "a.example", "--dir", at],
            &["quick", "add", "--terminal", "ls", "--name", "look", "--dir", at],
            &["comment", "add", repository.join("a.txt").to_str().unwrap(), "1", "why", "--dir", at],
            &["approval", "add", "proposal:feature", "--title", "Idea", "--body", "text", "--dir", at],
        ] {
            let output = run(root.path(), arguments);
            assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
        }
        let made = json(root.path(), &["new", "--dir", at, "--title", "first", "--json"]);
        Self { session: made["id"].as_str().unwrap().to_owned(), root }
    }

    /// 移除 `removed` 之後，每個命令的結果。各用各的設定檔，資料共用
    fn answers(&self, name: &str, removed: &BTreeSet<String>) -> BTreeMap<&'static str, Answer> {
        let config = self.root.path().join("configs").join(name);
        fs::create_dir_all(config.join("agent-management")).unwrap();
        let list = removed.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(", ");
        fs::write(config.join("agent-management/config.toml"), format!("[plugins]\ndisabled = [{list}]\n")).unwrap();
        let (repository, missing) = (self.root.path().join("api"), self.root.path().join("missing"));
        let fill = |word: &str| match word {
            "{dir}" => repository.display().to_string(),
            "{missing}" => missing.display().to_string(),
            "{session}" => self.session.clone(),
            other => other.to_owned(),
        };
        let ask = |probe: &str| {
            let mut asked = command(self.root.path());
            asked.env("XDG_CONFIG_HOME", &config).args(probe.split(' ').map(fill));
            let output = asked.output().unwrap();
            let printed = [output.stdout, output.stderr].concat();
            (output.status.code(), String::from_utf8(printed).unwrap())
        };
        PROBES.iter().map(|(_, probe)| (*probe, ask(probe))).collect()
    }
}

/// 固定順序的假亂數（xorshift），失敗時照名稱就能重做同一組
fn random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// 要試的組合：（名稱、移除哪些）
fn combinations(catalog: &Catalog) -> Vec<(String, BTreeSet<String>)> {
    let without = |kept: &dyn Fn(&str) -> bool| catalog.keys().filter(|id| !kept(id)).cloned().collect();
    let mut found = vec![("all-removed".to_owned(), without(&|_| false))];
    for (id, needed) in catalog {
        found.push((format!("without-{id}"), without(&|one| one != id)));
        found.push((format!("only-{id}"), without(&|one| one == id || needed.iter().any(|other| other == one))));
    }
    let mut state = 0x2026_1223;
    for number in 0..RANDOM {
        let removed = catalog.keys().filter(|_| random(&mut state).is_multiple_of(2)).cloned().collect();
        found.push((format!("random-{number}"), removed));
    }
    found
}

fn catalog(root: &Path) -> Catalog {
    let all = json(root, &["extension", "list", "--json"]);
    let listed = all.as_array().unwrap().iter().filter(|one| one["removable"] == true && !one["requires"].is_null());
    listed
        .map(|one| {
            let needed = one["requires"].as_array().unwrap().iter().map(|id| id.as_str().unwrap().to_owned());
            (one["id"].as_str().unwrap().to_owned(), needed.collect())
        })
        .collect()
}

#[test]
fn removing_plugins_never_changes_what_the_others_do() {
    let stage = Stage::new();
    let catalog = catalog(stage.root.path());
    let covered: BTreeSet<&str> = PROBES.iter().flat_map(|(needed, _)| *needed).copied().chain(WINDOW_ONLY).collect();
    let removable: BTreeSet<&str> = catalog.keys().map(String::as_str).collect();
    assert_eq!(covered, removable, "每個可移除的 plugin 都要有一個命令");

    let whole = stage.answers("whole", &BTreeSet::new());
    let gone = |answer: &Answer| answer.0 == Some(3) && answer.1.contains("extension enable");
    for (probe, answer) in &whole {
        assert!(!gone(answer) && matches!(answer.0, Some(0 | 1 | 3)), "{probe}: {answer:?}");
    }
    let check = |name: &str, removed: &BTreeSet<String>| {
        let answers = stage.answers(name, removed);
        for (needed, probe) in PROBES {
            let works =
                needed.iter().all(|id| !removed.contains(*id) && catalog[*id].iter().all(|one| !removed.contains(one)));
            let answer = &answers[probe];
            if works && probe == OVERVIEW.0 && removed.contains(OVERVIEW.1) {
                assert_eq!(*answer, (Some(0), String::new()), "{name}: `{probe}`");
            } else if works {
                assert_eq!(answer, &whole[probe], "{name}: `{probe}` 變了；移除了 {removed:?}");
            } else {
                assert!(gone(answer), "{name}: `{probe}` 應該拒絕：{answer:?}；移除了 {removed:?}");
            }
        }
    };
    let all = combinations(&catalog);
    thread::scope(|scope| {
        for part in all.chunks(all.len().div_ceil(WORKERS)) {
            scope.spawn(|| part.iter().for_each(|(name, removed)| check(name, removed)));
        }
    });
}
