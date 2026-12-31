//! Git 分頁的歷史：目前分支，或所有分支加上線圖。點 commit 展開它動到的檔案。

use super::manage::COMMIT;
use super::rows::header;
use super::{Git, SEPARATOR};
use crate::actions::inspect::{self, Target};
use crate::actions::worktree::{repository, trace};
use crate::gui::addons::tabs::changes::listing::{Shape, list};
use crate::gui::addons::tabs::status_tone;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::time::ago;
use am_explorer::git::changes::Status;
use am_explorer::git::graph::{Edge, Half, Kind, Label, Row};
use am_plugin::{Action, Graph, GraphHalf, GraphLabel, GraphLine, TabRow};

const ALL: &str = "history:all";
const CURRENT: &str = "history:current";
/// 「在哪一問做的」那一列的代號開頭
pub(super) const TRACE: &str = "trace:";
/// 一個 commit 上面最多幾個標籤：剛開的 worktree 常全停在同一個 commit
const LABELS: usize = 4;

/// 動作是切換看法時，是不是要看所有分支
pub(super) fn scope(action: &str) -> Option<bool> {
    match action {
        ALL => Some(true),
        CURRENT => Some(false),
        _ => None,
    }
}

pub(super) fn rows(git: &Git, target: &Target) -> Vec<TabRow> {
    let open = !git.saved.closed.contains("history");
    let all = git.saved.all_branches;
    let button =
        Action { checked: all, switch: true, ..Action::new(if all { CURRENT } else { ALL }, tr("All branches")) };
    let mut rows = vec![TabRow { buttons: vec![button], ..header("history", tr("History"), open) }];
    if open {
        let read = if all { graphed(git, target, &mut rows) } else { straight(git, target, &mut rows) };
        // 寫在這一區裡：歷史讀不出來時，改動與切換看法的開關還是要能用
        if let Err(problem) = read {
            rows.push(failed(&problem));
        }
    }
    rows
}

fn failed(problem: &Problem) -> TabRow {
    TabRow { tone: "danger".to_owned(), ..TabRow::note(problem.to_string()) }
}

/// 一個 commit 列上兩種看法一樣的部分
fn commit_row(git: &Git, hash: &str, subject: &str, meta: [&str; 3], revert: bool) -> TabRow {
    let id = format!("{COMMIT}{hash}");
    let mut menu = vec![Action::new("copy", tr("Copy hash")), Action::new("new-branch", tr("New branch from here…"))];
    if git.context.enabled("tag") {
        menu.push(Action::new("new-tag", tr("New tag from here…")));
    }
    // 目前分支上的可以還原，別的分支上的可以拿過來
    menu.push(if revert {
        Action::new("revert", tr("Revert this commit"))
    } else {
        Action::new("cherry-pick", tr("Cherry-pick onto the current branch"))
    });
    TabRow {
        refer: format!("commit:{hash}"),
        text: subject.to_owned(),
        detail: meta.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "),
        expanded: Some(git.open_commits.contains(hash)),
        selected: git.selected == id,
        menu,
        id,
        ..TabRow::default()
    }
}

/// 展開的 commit 上面那一列：在哪一問的期間做的；點它打開那段對話
fn traced(git: &Git, target: &Target, hash: &str) -> Option<TabRow> {
    let made = trace::lookup(&git.context, target.top.as_deref()?, hash)?;
    let label = made.label();
    Some(match made.title {
        Some(_) => TabRow { id: format!("{TRACE}{hash}"), text: label, depth: 1, ..TabRow::default() },
        None => TabRow { depth: 1, ..TabRow::note(label) },
    })
}

/// 展開的 commit 動到的檔案
fn files(git: &Git, target: &Target, hash: &str) -> Outcome<Vec<TabRow>> {
    let files = inspect::commit_files(target, hash)?;
    let files: Vec<_> = files.into_iter().map(|file| (file.path, file.status)).collect();
    let shape = Shape { tree: git.saved.tree, closed: &git.folders, depth: 1 };
    let file = |path: &str, status: &Status| TabRow {
        id: format!("cf:{hash}{SEPARATOR}{path}"),
        tone: status_tone(*status).to_owned(),
        ..TabRow::default()
    };
    let mut rows = list(shape, hash, &files, file, |_| TabRow::default());
    rows.splice(0..0, traced(git, target, hash));
    Ok(rows)
}

fn more() -> TabRow {
    TabRow { id: "more".to_owned(), text: tr("Load more…").to_owned(), tone: "muted".to_owned(), ..TabRow::default() }
}

fn straight(git: &Git, target: &Target, rows: &mut Vec<TabRow>) -> Outcome {
    let commits = inspect::log(target, git.limit)?;
    let full = commits.len() >= git.limit;
    for commit in commits {
        let when = ago(commit.at);
        let meta = [commit.short.as_str(), commit.author.as_str(), when.as_str()];
        let row = commit_row(git, &commit.hash, &commit.subject, meta, true);
        let shown = row.expanded == Some(true);
        rows.push(row);
        if shown {
            rows.extend(files(git, target, &commit.hash).unwrap_or_else(|problem| vec![failed(&problem)]));
        }
    }
    if full {
        rows.push(more());
    }
    Ok(())
}

fn graphed(git: &Git, target: &Target, rows: &mut Vec<TabRow>) -> Outcome {
    let found = repository::graph(target, git.limit)?;
    let columns = small(found.rows.iter().map(Row::width).max().unwrap_or_default());
    let graph = |lines| Graph { columns, lines, ..Graph::default() };
    let mut below = Vec::new();
    for ((commit, lanes), labels) in found.commits.iter().zip(&found.rows).zip(&found.labels) {
        let when = ago(commit.at);
        let meta = [commit.short.as_str(), commit.author.as_str(), when.as_str()];
        // 不在目前分支上的沒有東西可以還原
        let revert = found.current.contains(&commit.hash);
        let mut row = commit_row(git, &commit.hash, &commit.subject, meta, revert);
        row.graph = Some(Graph {
            node: Some((small(lanes.column), small(lanes.color))),
            merge: commit.parents.len() > 1,
            labels: marks(labels),
            ..graph(lanes.edges.iter().map(line).collect())
        });
        below = lanes.continuing().into_iter().map(|(column, color)| through(column, color)).collect();
        let shown = row.expanded == Some(true);
        rows.push(row);
        if shown {
            // 讀不出這一個的檔案，後面的歷史照列
            let inside = files(git, target, &commit.hash).unwrap_or_else(|problem| vec![failed(&problem)]);
            rows.extend(inside.into_iter().map(|one| TabRow { graph: Some(graph(below.clone())), ..one }));
        }
    }
    if found.commits.len() >= git.limit {
        rows.push(TabRow { graph: Some(graph(below)), ..more() });
    }
    Ok(())
}

fn small(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn line(edge: &Edge) -> GraphLine {
    let half = match edge.half {
        Half::Upper => GraphHalf::Upper,
        Half::Lower => GraphHalf::Lower,
    };
    GraphLine { from: small(edge.from), to: small(edge.to), color: small(edge.color), half }
}

fn through(column: usize, color: usize) -> GraphLine {
    let column = small(column);
    GraphLine { from: column, to: column, color: small(color), half: GraphHalf::Through }
}

fn label(one: &Label) -> GraphLabel {
    let style = match one.kind {
        Kind::Here => "here",
        Kind::Worktree => "worktree",
        Kind::Branch => "branch",
        Kind::Remote => "remote",
    };
    GraphLabel { text: one.text(), style }
}

fn marks(labels: &[Label]) -> Vec<GraphLabel> {
    let mut shown: Vec<GraphLabel> = labels.iter().take(LABELS).map(label).collect();
    let rest = labels.len().saturating_sub(LABELS);
    if rest > 0 {
        shown.push(GraphLabel { text: format!("+{rest}"), style: "remote" });
    }
    shown
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use am_plugin::{Response, TabRow};

    use super::super::Git;
    use super::super::test::{ask, git};
    use super::{COMMIT, Kind, Label, marks};
    use crate::actions::Context;

    fn row<'found>(found: &'found Response, subject: &str) -> &'found TabRow {
        found.bottom.iter().find(|one| one.text == subject).unwrap()
    }

    fn labels(row: &TabRow) -> Vec<(&str, &str)> {
        row.graph.as_ref().unwrap().labels.iter().map(|one| (one.text.as_str(), one.style)).collect()
    }

    #[test]
    fn all_branches_show_the_graph_and_where_each_worktree_is() {
        let root = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(root.path()).unwrap();
        let directory = base.join("repo");
        fs::create_dir_all(&directory).unwrap();
        git(&directory, &["init", "-q", "-b", "main"]);
        git(&directory, &["config", "commit.gpgsign", "false"]);
        let commit = |place: &Path, file: &str| {
            fs::write(place.join(file), file).unwrap();
            git(place, &["add", "."]);
            git(place, &["commit", "-qm", file]);
        };
        let mut plugin = Git::new(Context::at(root.path()));
        // 還沒有任何 commit 時是空的歷史，不是錯誤
        let empty = ask(&mut plugin, &directory, Some("history:all"), None, None);
        assert_eq!((empty.message.as_str(), empty.bottom.last().unwrap().id.as_str()), ("", "h:history"));
        ask(&mut plugin, &directory, Some("history:current"), None, None);

        commit(&directory, "start");
        git(&directory, &["worktree", "add", "-q", "-b", "side", "../side"]);
        commit(&base.join("side"), "aside");
        git(&directory, &["worktree", "add", "-q", "--detach", "../loose"]);
        commit(&base.join("loose"), "adrift");
        commit(&directory, "ahead");
        // 快照那類的 ref 不畫
        git(&base.join("loose"), &["update-ref", "refs/agent-management/x/1", "HEAD"]);

        let current = ask(&mut plugin, &directory, None, None, None);
        assert!(current.bottom.iter().all(|one| one.text != "aside" && one.graph.is_none()));
        assert!(!current.bottom.iter().find(|one| one.id == "h:history").unwrap().buttons[0].checked);

        ask(&mut plugin, &directory, Some("close:history"), None, None);
        let all = ask(&mut plugin, &directory, Some("history:all"), Some("h:history"), None);
        let ahead = row(&all, "ahead").id.clone();
        let tagged = ask(&mut plugin, &directory, Some("new-tag"), Some(&ahead), None).jump.unwrap();
        assert_eq!((tagged.tab.as_str(), tagged.action), ("tag", format!("new:{}", ahead.trim_start_matches(COMMIT))));
        assert!(all.bottom.iter().find(|one| one.id == "h:history").unwrap().buttons[0].checked);
        assert_eq!(labels(row(&all, "ahead")), [("main · repo", "here")]);
        assert_eq!(labels(row(&all, "aside")), [("side", "worktree")]);
        assert_eq!(labels(row(&all, "adrift")), [("loose (detached)", "worktree")]);
        assert_eq!(row(&all, "start").graph.as_ref().unwrap().columns, 3);
        let offers = |subject| row(&all, subject).menu.iter().any(|one| one.id == "revert");
        assert!(offers("ahead") && offers("start") && !offers("aside"));
        let picks = |subject| row(&all, subject).menu.iter().any(|one| one.id == "cherry-pick");
        assert!(picks("aside") && !picks("start"));

        // 展開的檔案列上，線要穿過去
        let aside = row(&all, "aside").id.clone();
        let opened = ask(&mut plugin, &directory, None, Some(&aside), None);
        assert_eq!(opened.show.map(|one| one.commit), Some(aside.trim_start_matches("c:").to_owned()));
        let file = opened.bottom.iter().find(|one| one.id.starts_with("cf:")).unwrap();
        let graph = file.graph.as_ref().unwrap();
        assert!(graph.node.is_none() && !graph.lines.is_empty());
        // 看法記下來
        assert!(Git::new(Context::at(root.path())).saved.all_branches);
    }
    /// submodule 的 `git worktree list` 列的不是工作目錄；別的 worktree 壞掉不影響這一個
    #[test]
    fn a_submodule_knows_itself_and_a_broken_worktree_is_skipped() {
        let root = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(root.path()).unwrap();
        let commit = |place: &Path| git(place, &["commit", "-q", "--no-gpg-sign", "--allow-empty", "-m", "start"]);
        for name in ["library", "app"] {
            fs::create_dir_all(base.join(name)).unwrap();
            git(&base.join(name), &["init", "-q", "-b", "main"]);
            commit(&base.join(name));
        }
        let app = base.join("app");
        git(&app, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", "../library", "lib"]);
        let mut plugin = Git::new(Context::at(root.path()));
        let inside = ask(&mut plugin, &app.join("lib"), Some("history:all"), None, None);
        let start = row(&inside, "start");
        assert_eq!(labels(start)[0], ("main · lib", "here"));
        assert!(start.menu.iter().any(|one| one.id == "revert"));

        git(&app, &["worktree", "add", "-q", "--detach", "../broken"]);
        fs::write(app.join(".git/worktrees/broken/HEAD"), format!("{}\n", "1".repeat(40))).unwrap();
        let found = ask(&mut plugin, &app, None, None, None);
        assert_eq!(labels(row(&found, "start")), [("main · app", "here")]);
    }

    #[test]
    fn the_current_worktree_stays_on_a_crowded_graph() {
        let root = tempfile::tempdir().unwrap();
        let directory = fs::canonicalize(root.path()).unwrap();
        git(&directory, &["init", "-q", "-b", "main"]);
        git(&directory, &["config", "commit.gpgsign", "false"]);
        let commit = |subject: &str, date: &str| {
            git(&directory, &["commit", "-q", "--allow-empty", "-m", subject, "--date", date]);
        };
        commit("mine", "2000-01-01T00:00:00Z");
        git(&directory, &["checkout", "-qb", "busy"]);
        git(&directory, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
        git(&directory, &["checkout", "-q", "main"]);
        let mut plugin = Git::new(Context::at(root.path()));
        plugin.limit = 1;
        let all = ask(&mut plugin, &directory, Some("history:all"), None, None);
        assert_eq!(labels(row(&all, "mine"))[0].1, "here");
    }

    #[test]
    fn many_labels_on_one_commit_are_cut_short() {
        let one = |name: &str| Label { branch: name.to_owned(), folder: String::new(), kind: Kind::Branch };
        let texts = |names: &[&str]| -> Vec<String> {
            marks(&names.iter().map(|name| one(name)).collect::<Vec<_>>()).into_iter().map(|one| one.text).collect()
        };
        assert_eq!(texts(&["a", "b", "c", "d"]), ["a", "b", "c", "d"]);
        assert_eq!(texts(&["a", "b", "c", "d", "e", "f"]), ["a", "b", "c", "d", "+2"]);
    }
}
