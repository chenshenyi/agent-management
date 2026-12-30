use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::{self, JoinHandle};

use super::{Report, Running, What, delete, survey};
use crate::actions::web::terminals;
use crate::actions::{Context, session};
use crate::model::session::Mode;
use crate::model::session::claude;
use crate::model::session::queue::{self, Queued};
use am_chat::transcripts;
use am_core::problem::{Outcome, Problem};
use am_core::process;

const FIRST: &str = "11111111-1111-4111-8111-111111111111";
const SECOND: &str = "22222222-2222-4222-8222-222222222222";

struct Stage {
    root: tempfile::TempDir,
    context: Context,
    work: PathBuf,
    trashed: RefCell<Vec<String>>,
}

impl Stage {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let work = fs::canonicalize(root.path()).unwrap().join("work");
        fs::create_dir_all(&work).unwrap();
        let stage = Self { root, context, work, trashed: RefCell::default() };
        stage.claude("echo '[]'");
        stage
    }

    /// 假的 claude：`agents --json` 印什麼由腳本決定
    fn claude(&self, script: &str) {
        let program = self.root.path().join("claude-fake");
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
        let file = self.context.local.config_file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, format!("[claude]\nprogram = \"{}\"\n", program.display())).unwrap();
    }

    fn record(&self, id: &str) -> PathBuf {
        let folder = claude::config_directory(&self.context.local.home)
            .join("projects")
            .join(transcripts::folder_name(&self.work));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("{id}.jsonl"));
        let line = serde_json::json!({ "type": "user", "cwd": self.work, "message": { "content": "talk" } });
        fs::write(&file, format!("{line}\n")).unwrap();
        file
    }

    /// 在側欄裡的一段
    fn managed(&self, id: &str) {
        self.record(id);
        session::past::adopt(&self.context, &self.work, id, Some("mine")).unwrap();
    }

    fn delete(&self, what: &What, ids: &[&str], stoppable: &[&str]) -> Report {
        let ids: Vec<String> = ids.iter().map(|one| (*one).to_owned()).collect();
        let stoppable: BTreeSet<String> = stoppable.iter().map(|one| (*one).to_owned()).collect();
        delete(&self.context, what, &ids, &stoppable, |path| {
            self.trashed.borrow_mut().push(path.file_name().unwrap().to_string_lossy().into_owned());
            fs::rename(path, PathBuf::from(format!("{}.trashed", path.display())))
                .map_err(|error| Problem::io("trash", path, &error))
        })
    }

    fn conversations(&self) -> What {
        What::Conversations(self.work.clone())
    }

    fn reasons(report: &Report) -> String {
        report.problems.iter().map(|one| one.reason.clone()).collect::<Vec<_>>().join("\n")
    }

    /// 一個名字叫 `name` 的行程，假 claude 在它還活著時把它列成開著 `id`
    fn outside(&self, name: &str, id: &str) -> (u32, JoinHandle<()>) {
        let mut child = Command::new("/bin/sleep").arg0(name).arg("60").spawn().unwrap();
        let pid = child.id();
        // 要有人收，結束後才不會留成殭屍
        let reaper = thread::spawn(move || drop(child.wait()));
        self.claude(&format!(
            "if kill -0 {pid} 2>/dev/null; then echo '[{{\"sessionId\":\"{id}\",\"pid\":{pid}}}]'; else echo '[]'; fi"
        ));
        (pid, reaper)
    }
}

#[test]
fn several_go_to_the_trash_and_one_failure_does_not_stop_the_rest() {
    let stage = Stage::new();
    let first = stage.record(FIRST);
    fs::create_dir_all(first.with_extension("")).unwrap();
    stage.managed(SECOND);
    let report = stage.delete(&stage.conversations(), &[FIRST, "33333333-3333-4333-8333-333333333333", SECOND], &[]);
    assert_eq!(report.removed, [FIRST, SECOND]);
    assert!(Stage::reasons(&report).contains("does not have this conversation"), "{report:?}");
    assert_eq!(stage.trashed.borrow().len(), 3, "紀錄、附屬資料夾、側欄那一段的紀錄");
    assert!(stage.context.store.get(SECOND).unwrap().is_none());
    assert!(report.summary().starts_with("Deleted 2; not deleted:"), "{}", report.summary());
}

#[test]
fn removing_records_keeps_the_conversations() {
    let stage = Stage::new();
    stage.managed(FIRST);
    let report = stage.delete(&What::Records, &[FIRST], &[]);
    assert_eq!((report.removed.len(), stage.trashed.borrow().len()), (1, 0), "{report:?}");
    assert!(stage.context.store.get(FIRST).unwrap().is_none() && stage.record(FIRST).is_file());
}

#[test]
fn a_trash_failure_keeps_the_record_in_the_sidebar() {
    let stage = Stage::new();
    stage.managed(FIRST);
    let refusing = |_: &Path| -> Outcome { Err(Problem::Fatal("no trash".to_owned())) };
    let report = delete(&stage.context, &stage.conversations(), &[FIRST.to_owned()], &BTreeSet::new(), refusing);
    assert!(Stage::reasons(&report).contains("no trash"));
    assert!(stage.context.store.get(FIRST).unwrap().is_some());
}

#[test]
fn a_running_one_is_stopped_only_when_allowed_and_its_queue_goes_too() {
    let stage = Stage::new();
    stage.managed(FIRST);
    // 背景執行：鎖的主人是一個自成群組的行程
    let mut child = Command::new("/bin/sleep").arg("60").process_group(0).spawn().unwrap();
    let pid = child.id();
    let reaper = thread::spawn(move || drop(child.wait()));
    let lease = stage.context.store.acquire(FIRST, Mode::Headless).unwrap();
    let holder = stage.context.store.state_directory(FIRST).join("holder.json");
    fs::write(holder, format!("{{\"mode\":\"headless\",\"pid\":{pid}}}")).unwrap();
    queue::save(&stage.context.store, FIRST, &[Queued::new("next".to_owned(), Vec::new())]).unwrap();
    let listed = survey(&stage.context, &stage.conversations(), &[FIRST.to_owned()]);
    assert_eq!(listed.first().unwrap().running, Some(Running::Background));

    let refused = stage.delete(&stage.conversations(), &[FIRST], &[]);
    assert!(Stage::reasons(&refused).contains("It is running"), "{refused:?}");
    assert_eq!(queue::load(&stage.context.store, FIRST).unwrap().len(), 1);

    let opened = terminals::open(&stage.context, &stage.work, Some(FIRST.to_owned())).unwrap();
    // 行程結束時鎖跟著放開
    let release = thread::spawn(move || {
        reaper.join().unwrap();
        drop(lease);
    });
    let report = stage.delete(&stage.conversations(), &[FIRST], &[FIRST]);
    release.join().unwrap();
    assert_eq!((report.removed.len(), report.terminals.clone()), (1, vec![opened.id]), "{report:?}");
    assert!(!stage.context.store.data_directory(FIRST).exists(), "排隊的跟紀錄一起清掉");
}

#[test]
fn a_claude_in_an_outside_terminal_is_checked_before_it_is_signalled() {
    let stage = Stage::new();
    stage.record(FIRST);
    let (pid, reaper) = stage.outside("claude", FIRST);
    let listed = survey(&stage.context, &stage.conversations(), &[FIRST.to_owned()]);
    assert_eq!(listed.first().unwrap().running, Some(Running::Outside(pid)));
    let refused = stage.delete(&stage.conversations(), &[FIRST], &[]);
    assert_eq!((refused.removed.len(), stage.trashed.borrow().len()), (0, 0));

    let report = stage.delete(&stage.conversations(), &[FIRST], &[FIRST]);
    assert_eq!(report.removed, [FIRST], "{report:?}");
    reaper.join().unwrap();
}

#[test]
fn a_process_that_is_not_claude_or_has_no_pid_is_left_alone() {
    let stage = Stage::new();
    stage.record(FIRST);
    let (pid, _reaper) = stage.outside("something-else", FIRST);
    let report = stage.delete(&stage.conversations(), &[FIRST], &[FIRST]);
    assert!(Stage::reasons(&report).contains("does not look like Claude Code"), "{report:?}");
    assert!(process::signal("0", &pid.to_string()).unwrap(), "沒有送訊號");
    process::signal("KILL", &pid.to_string()).unwrap();

    stage.claude(&format!("echo '[{{\"sessionId\":\"{FIRST}\"}}]'"));
    let unidentified = stage.delete(&stage.conversations(), &[FIRST], &[FIRST]);
    assert!(Stage::reasons(&unidentified).contains("cannot be identified"), "{unidentified:?}");
    assert_eq!(stage.trashed.borrow().len(), 0);
}
