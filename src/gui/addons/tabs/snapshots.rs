//! 內建的「改動」分頁（選到 session 才有）：每次送出訊息前的快照，與那一回合動到的檔案。
//! 一個回合是一個 commit；點它展開動到的檔案並請主程式在中間欄看整個 commit，點檔案看那個檔案的改動。

use std::path::Path;
use std::time::Duration;

use crate::actions::inspect::{self, Target};
use crate::actions::{Context, snapshot};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::git::changes::Status;
use am_plugin::{Method, Plugin, Query, Response, Show, TabRow};

const INTERVAL: Duration = Duration::from_secs(5);

/// 檔案列的代號：commit 與路徑中間隔一個不會出現在兩者裡的字元
const SEPARATOR: char = '\u{1f}';

pub struct Snapshots {
    context: Context,
    /// 展開的回合（commit 的 hash）
    open: Option<String>,
}

impl Snapshots {
    pub const fn new(context: Context) -> Self {
        Self { context, open: None }
    }

    /// 點了一列：commit 列展開或收合並請主程式看它；檔案列請主程式看那個檔案
    fn pick(&mut self, item: &str) -> Option<Show> {
        if let Some((commit, path)) = item.split_once(SEPARATOR) {
            return Some(Show { commit: commit.to_owned(), path: path.to_owned(), ..Show::default() });
        }
        if item.is_empty() || item == "-" {
            return None;
        }
        self.open = if self.open.as_deref() == Some(item) { None } else { Some(item.to_owned()) };
        Some(Show { commit: item.to_owned(), ..Show::default() })
    }

    const fn tone(status: Status) -> &'static str {
        match status {
            Status::Added | Status::Untracked | Status::Renamed => "success",
            Status::Deleted | Status::Conflict => "danger",
            Status::Modified => "warning",
            Status::Ignored => "muted",
        }
    }

    fn rows(&self, directory: &Path, session_id: &str) -> Outcome<Vec<TabRow>> {
        let session = self
            .context
            .store
            .get(session_id)?
            .ok_or_else(|| Problem::Refused(tr("This session is gone").to_owned()))?;
        let turns = snapshot::turns(&self.context, &session)?;
        let mut rows = Vec::new();
        for turn in turns {
            let commit = turn.commit;
            let changed = !commit.hash.is_empty();
            let open = changed && self.open.as_deref() == Some(commit.hash.as_str());
            rows.push(TabRow {
                id: if changed { commit.hash.clone() } else { "-".to_owned() },
                text: commit.subject.clone(),
                detail: if changed { commit.when.clone() } else { trf!("No changes · {when}", when = commit.when) },
                tone: if changed { String::new() } else { "muted".to_owned() },
                ..TabRow::default()
            });
            if open {
                let target = Target::open(directory)?;
                for file in inspect::commit_files(&target, &commit.hash)? {
                    rows.push(TabRow {
                        id: format!("{}{SEPARATOR}{}", commit.hash, file.path),
                        text: file.path,
                        depth: 1,
                        tone: Self::tone(file.status).to_owned(),
                        ..TabRow::default()
                    });
                }
            }
        }
        Ok(rows)
    }
}

impl Plugin for Snapshots {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())?;
        let Some(session) = query.session.as_deref() else {
            return Ok(Response {
                lines: vec![tr("Select a session to see its snapshots.").to_owned()],
                ..Response::default()
            });
        };
        let show = query.item.as_deref().filter(|_| query.action.is_none()).and_then(|item| self.pick(item));
        let rows = self.rows(&directory, session).map_err(|problem| problem.to_string())?;
        let lines = if rows.is_empty() {
            vec![
                tr("No snapshots yet (the folder has to be a git repo; one is saved when a message is sent).")
                    .to_owned(),
            ]
        } else {
            vec![tr("A snapshot from before each message, and the files changed after it.").to_owned()]
        };
        Ok(Response { rows, lines, show, ..Response::default() })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use am_plugin::{Method, Plugin, Query};

    use super::Snapshots;
    use crate::actions::{Context, session, snapshot};

    fn git(directory: &Path, arguments: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(arguments)
            .current_dir(directory)
            .status()
            .unwrap();
        assert!(status.success(), "{arguments:?}");
    }

    /// 舊的改動分頁會做的事：列回合、點開看檔案、點檔案看那個檔案的改動
    #[test]
    fn a_turn_expands_into_its_files_and_asks_to_be_shown() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("repo");
        fs::create_dir_all(&directory).unwrap();
        git(&directory, &["init", "-q"]);
        fs::write(directory.join("a.txt"), "one").unwrap();
        git(&directory, &["add", "."]);
        git(&directory, &["commit", "-qm", "start"]);
        let context = Context::at(root.path());
        let session = session::create(&context, &directory, "t", "").unwrap();
        snapshot::take(&context, &session, "第一則訊息");
        fs::write(directory.join("a.txt"), "two").unwrap();

        let mut plugin = Snapshots::new(context);
        let ask = |tab: &mut Snapshots, item: Option<&str>| {
            let query = Query {
                directory: Some(directory.clone()),
                session: Some(session.id.clone()),
                item: item.map(str::to_owned),
                ..Query::default()
            };
            tab.call(Method::Tab, &query).unwrap()
        };

        assert_eq!(
            ask(&mut plugin, None).lines,
            ["A snapshot from before each message, and the files changed after it."]
        );
        let listed = ask(&mut plugin, None);
        assert_eq!(listed.rows.len(), 1);
        assert_eq!(listed.rows[0].text, "第一則訊息");
        let hash = listed.rows[0].id.clone();

        let opened = ask(&mut plugin, Some(&hash));
        assert_eq!(opened.show.as_ref().map(|one| (one.commit.as_str(), one.path.as_str())), Some((hash.as_str(), "")));
        assert_eq!(
            opened.rows.iter().map(|row| (row.depth, row.text.as_str())).collect::<Vec<_>>(),
            [(0, "第一則訊息"), (1, "a.txt")]
        );
        let file = opened.rows[1].id.clone();
        let shown = ask(&mut plugin, Some(&file));
        assert_eq!(shown.show.map(|one| one.path), Some("a.txt".to_owned()));
        // 再點一次 commit 收合
        let closed = ask(&mut plugin, Some(&hash));
        assert_eq!(closed.rows.len(), 1);
        // 沒選 session 的提示
        let none = plugin.call(Method::Tab, &Query { directory: Some(directory.clone()), ..Query::default() }).unwrap();
        assert_eq!(none.lines, ["Select a session to see its snapshots."]);
    }
}
