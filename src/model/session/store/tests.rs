use std::fs;
use std::iter;
use std::thread;
use std::time::Duration;

use super::{HOLDER, PROMPT, Store};
use crate::model::session::{Mode, Session, State};

#[test]
fn stray_and_broken_entries_do_not_hide_other_sessions() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::new(root.path(), root.path(), root.path());
    let good = Session {
        version: 3,
        id: "good".to_owned(),
        title: String::new(),
        directory: root.path().to_path_buf(),
        created_at: String::new(),
        ..Session::default()
    };
    store.save(&good).unwrap();
    fs::write(root.path().join("sessions/.DS_Store"), "x").unwrap();
    fs::create_dir_all(store.data_directory("broken")).unwrap();
    fs::write(store.data_directory("broken").join("session.json"), "{").unwrap();
    assert_eq!(store.list().unwrap(), [good]);
}

#[test]
fn a_session_from_the_previous_version_still_loads() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::new(root.path(), root.path(), root.path());
    fs::create_dir_all(store.data_directory("old")).unwrap();
    let text = r#"{"version":8,"id":"old","title":"t","directory":"/x","created_at":"c","model":"haiku"}"#;
    fs::write(store.data_directory("old").join("session.json"), text).unwrap();
    let found = store.get("old").unwrap().unwrap();
    assert_eq!((found.model.as_deref(), found.permission_mode, found.output_style), (Some("haiku"), None, None));
}

#[test]
fn old_layout_is_moved_once() {
    let root = tempfile::tempdir().unwrap();
    let [data, state, cache] = ["data", "state", "cache"].map(|name| root.path().join(name));
    let store = Store::new(&data, &state, &cache);
    let old = data.join("sessions/one");
    fs::create_dir_all(&old).unwrap();
    let session = Session {
        version: 3,
        id: "one".to_owned(),
        title: String::new(),
        directory: root.path().to_path_buf(),
        created_at: String::new(),
        ..Session::default()
    };
    fs::write(old.join("session.json"), serde_json::to_vec(&session).unwrap()).unwrap();
    for name in ["run.log", "exit.json", "run.lock", "holder.json", "open.command", "settings-terminal.json"] {
        fs::write(old.join(name), "{}").unwrap();
    }
    fs::write(data.join("workspace.lock"), "").unwrap();

    store.migrate().unwrap();
    let left: Vec<_> = fs::read_dir(&old).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(left, ["session.json"]);
    assert!(store.state_directory("one").join("exit.json").is_file());
    assert!(!data.join("workspace.lock").exists());
    fs::write(old.join("run.lock"), "").unwrap();
    store.migrate().unwrap();
    assert!(old.join("run.lock").exists(), "第二次不再掃");
}

#[test]
fn a_new_owner_is_waited_for_and_never_mistaken_for_the_last_one() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::new(root.path(), root.path(), root.path());
    let holder = store.state_directory("one").join(HOLDER);
    drop(store.acquire("one", Mode::Terminal).unwrap());
    assert!(!holder.exists(), "放開之後不留上一個行程的編號");
    // 被強制結束的留下了編號
    fs::write(&holder, r#"{"mode":"headless","pid":1}"#).unwrap();
    store.clear_holder("one");
    assert!(!holder.exists());

    // 拿到鎖、還沒寫下是誰
    let lease = store.acquire("one", Mode::Terminal).unwrap();
    let written = fs::read(&holder).unwrap();
    fs::remove_file(&holder).unwrap();
    let writing = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        fs::write(holder, written).unwrap();
    });
    // 電腦很忙時寫的那一邊可能等超過上限，那時回報錯誤；不能說成沒人用
    let found = iter::repeat_with(|| store.holder("one")).find_map(Result::ok);
    assert_eq!(found.unwrap().unwrap().mode, Mode::Terminal);
    writing.join().unwrap();
    // 有人在用時不動他的
    store.clear_holder("one");
    assert!(store.holder("one").unwrap().is_some());
    drop(lease);
    assert!(store.holder("one").unwrap().is_none());
}

#[test]
fn a_whole_id_is_found_without_reading_the_others() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::new(root.path(), root.path(), root.path());
    for id in ["ab", "abc", "b"] {
        store.save(&Session { id: id.to_owned(), ..Session::default() }).unwrap();
    }
    assert_eq!(store.find("ab").unwrap().id, "ab", "完整的 id 不算開頭相同");
    assert_eq!(store.find("abc").unwrap().id, "abc");
    for unclear in ["", "a", "x", "../sessions/b"] {
        assert!(store.find(unclear).is_err(), "{unclear}");
    }
}

#[test]
fn lease_marks_session_in_use_until_dropped() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::new(root.path(), root.path(), root.path());
    fs::create_dir_all(store.data_directory("one")).unwrap();
    let lease = store.acquire("one", Mode::Headless).unwrap();
    assert_eq!(store.state("one").unwrap(), State::Running);
    assert!(store.acquire("one", Mode::Terminal).is_err());
    drop(lease);
    assert_eq!(store.state("one").unwrap(), State::Idle);
    fs::write(store.data_directory("one").join(PROMPT), "x").unwrap();
    assert_eq!(store.state("one").unwrap(), State::Interrupted);
}

#[test]
fn a_full_id_is_read_directly_and_a_start_of_one_still_searches() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::new(root.path(), root.path(), root.path());
    let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
    let session = Session { id: id.to_owned(), directory: root.path().to_path_buf(), ..Session::default() };
    store.save(&session).unwrap();
    assert_eq!(store.find(id).unwrap().id, id);
    assert_eq!(store.find("0f8f").unwrap().id, id);
    assert!(store.find("7c9e6679-7425-40de-944b-e07fc1f90ae7").is_err());
    assert!(store.find("").is_err());
}
