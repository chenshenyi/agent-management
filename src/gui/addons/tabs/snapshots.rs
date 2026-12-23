//! 內建的「改動」分頁（選到 session 才有）：每次送出訊息前的快照，與那一回合動到的檔案。
//! 一個回合是一個 commit；點它展開動到的檔案並請主程式在中間欄看整個 commit，點檔案看那個檔案的改動。

use std::path::Path;
use std::time::Duration;

use crate::actions::conversation::restore;
use crate::actions::inspect::{self, Target};
use crate::actions::{Context, snapshot};
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::git::changes::Status;
use am_git::restore::Kind;
use am_plugin::{Action, Confirm, Method, Plugin, Query, Response, Show, TabRow};

const INTERVAL: Duration = Duration::from_secs(5);

/// 檔案列的代號：commit 與路徑中間隔一個不會出現在兩者裡的字元
const SEPARATOR: char = '\u{1f}';

/// 還原到第幾份快照之前；確認後的動作另外帶著是哪個 session 與預覽時的工作目錄
const RESTORE: &str = "restore:";
const CONFIRMED: &str = "confirm-restore";

fn restore_button(number: usize) -> Action {
    Action {
        id: format!("{RESTORE}{number}"),
        title: tr("Restore the files to before this message…").to_owned(),
        icon: "undo".to_owned(),
        ..Action::default()
    }
}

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

    fn session(&self, id: &str) -> Outcome<Session> {
        self.context.store.get(id)?.ok_or_else(|| Problem::Refused(tr("This session is gone").to_owned()))
    }

    /// 先列出會變的檔案，使用者確認才還原
    fn ask(&self, session: &Session, number: &str) -> Outcome<Option<Confirm>> {
        let number = number.parse().unwrap_or_default();
        let found = restore::preview(&self.context, session, number)?;
        let deleted = found.files.iter().any(|(kind, _)| *kind == Kind::Deleted);
        let about = trf!(
            "Put the files back to how they were before “{title}” was sent. The conversation, the branch and what is staged stay as they are, and a snapshot of the files as they are now is saved first.",
            title = found.title
        );
        Ok(Some(Confirm {
            title: tr("Restore files").to_owned(),
            text: format!("{about}\n\n{}", found.lines().join("\n")),
            warning: if deleted {
                tr("Files added since then are deleted, including ones you added yourself.")
            } else {
                ""
            }
            .to_owned(),
            label: tr("Restore files").to_owned(),
            action: CONFIRMED.to_owned(),
            item: format!("{number} {} {}", session.id, found.current),
        }))
    }

    /// 按了按鈕或在對話框裡確認；回傳要問的話，與檔案有沒有被換掉
    fn act(&self, session: &Session, query: &Query) -> Outcome<(Option<Confirm>, bool)> {
        let action = query.action.as_deref().unwrap_or_default();
        if let Some(number) = action.strip_prefix(RESTORE) {
            return Ok((self.ask(session, number)?, false));
        }
        let confirmed = query.item.as_deref().filter(|_| action == CONFIRMED).unwrap_or_default();
        if let [number, id, current] = confirmed.split(' ').collect::<Vec<_>>()[..] {
            // 對話框開著時換了 session：編號是另一個 session 的
            if id != session.id {
                return Err(Problem::Refused(tr("Another session was selected in the meantime").to_owned()));
            }
            restore::apply(&self.context, session, number.parse().unwrap_or_default(), current)?;
            return Ok((None, true));
        }
        Ok((None, false))
    }

    fn rows(&self, directory: &Path, session: &Session) -> Outcome<Vec<TabRow>> {
        let turns = snapshot::turns(&self.context, session)?;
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
                buttons: vec![restore_button(turn.number)],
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
        let session = self.session(session).map_err(|problem| problem.to_string())?;
        let (confirm, reload) = self.act(&session, query).map_err(|problem| problem.to_string())?;
        let rows = self.rows(&directory, &session).map_err(|problem| problem.to_string())?;
        let lines = if rows.is_empty() {
            vec![
                tr("No snapshots yet (the folder has to be a git repo; one is saved when a message is sent).")
                    .to_owned(),
            ]
        } else {
            vec![tr("A snapshot from before each message, and the files changed after it.").to_owned()]
        };
        let message = if reload { tr("The files are restored").to_owned() } else { String::new() };
        Ok(Response { rows, lines, show, confirm, reload, message, ..Response::default() })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use am_plugin::{Method, Plugin, Query};

    use super::Snapshots;
    use crate::actions::{Context, session, snapshot};
    use crate::model::session::{Mode, Session};

    fn git(directory: &Path, arguments: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(arguments)
            .current_dir(directory)
            .status()
            .unwrap();
        assert!(status.success(), "{arguments:?}");
    }

    /// 一個 repo 與一個 session：送出一則訊息之後改了 `a.txt`
    fn prepare(root: &Path) -> (PathBuf, Session, Snapshots) {
        let directory = root.join("repo");
        fs::create_dir_all(&directory).unwrap();
        git(&directory, &["init", "-q"]);
        fs::write(directory.join("a.txt"), "one").unwrap();
        git(&directory, &["add", "."]);
        git(&directory, &["commit", "-qm", "start"]);
        let context = Context::at(root);
        let session = session::create(&context, &directory, "t", "").unwrap();
        snapshot::take(&context, &session, "第一則訊息");
        fs::write(directory.join("a.txt"), "two").unwrap();
        (directory, session, Snapshots::new(context))
    }

    /// 舊的改動分頁會做的事：列回合、點開看檔案、點檔案看那個檔案的改動
    #[test]
    fn a_turn_expands_into_its_files_and_asks_to_be_shown() {
        let root = tempfile::tempdir().unwrap();
        let (directory, session, mut plugin) = prepare(root.path());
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

    /// 先問，確認後才換檔案；多出來的那一列可以再還原回來
    #[test]
    fn restoring_asks_first_and_can_be_undone() {
        let root = tempfile::tempdir().unwrap();
        let (directory, session, mut plugin) = prepare(root.path());
        let act = |tab: &mut Snapshots, action: &str, item: &str| {
            let query = Query {
                directory: Some(directory.clone()),
                session: Some(session.id.clone()),
                action: Some(action.to_owned()),
                item: Some(item.to_owned()),
                ..Query::default()
            };
            tab.call(Method::Tab, &query)
        };
        let listed = act(&mut plugin, "", "").unwrap();
        let button = listed.rows[0].buttons[0].id.clone();
        let asked = act(&mut plugin, &button, "").unwrap().confirm.unwrap();
        assert!(asked.text.contains("Change back: a.txt") && asked.warning.is_empty(), "{}", asked.text);
        assert_eq!(fs::read_to_string(directory.join("a.txt")).unwrap(), "two");
        let done = act(&mut plugin, &asked.action, &asked.item).unwrap();
        assert!(done.reload && done.rows.len() == 2);
        assert_eq!(fs::read_to_string(directory.join("a.txt")).unwrap(), "one");
        assert!(act(&mut plugin, &button, "").unwrap_err().contains("already"));
        // 有人在這個資料夾做事時不能還原
        let _busy = plugin.context.store.acquire(&session.id, Mode::Headless).unwrap();
        assert!(act(&mut plugin, "restore:2", "").unwrap_err().contains("is working in this folder"));
    }
}
