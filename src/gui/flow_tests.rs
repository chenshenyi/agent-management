//! 視窗的事件真的走一遍：開真的（測試後端的）視窗，背景的結果由這裡收，不跑定時工作（那會問真的 claude）。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use i_slint_backend_testing::{ElementHandle, init_no_event_loop};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle as _, LogicalSize, Model as _, SharedString};
use tempfile::TempDir;

use super::layout_tests::find::{center, click, labelled, press};
use super::start::{bind, build};
use super::ui::{AppWindow, DialogKind, Dialogs, Editor, Inspector, Preview};
use super::{Gui, addons, inspector, tick};
use crate::actions::{Context, approval};
use crate::model::approval::{Content, State};

pub struct Stage {
    pub gui: Rc<Gui>,
    pub window: AppWindow,
    root: TempDir,
}

impl Stage {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        init_no_event_loop();
        let window = AppWindow::new().unwrap();
        window.show().unwrap();
        let gui = build(Context::at(root.path()), &window).unwrap();
        bind(&window, &gui);
        Self { gui, window, root }
    }

    pub fn folder(&self, name: &str) -> PathBuf {
        let folder = fs::canonicalize(self.root.path()).unwrap().join(name);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// 有一個 commit 的 repo
    pub fn repository(&self, name: &str) -> PathBuf {
        let folder = self.folder(name);
        fs::write(folder.join("a.txt"), "one\n").unwrap();
        for arguments in [&["init", "-q"][..], &["add", "."], &["commit", "-qm", "start"]] {
            git(&folder, arguments);
        }
        folder
    }

    /// 收背景的結果，等到 `done`
    pub fn wait(&self, what: &str, done: impl Fn(&Self) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(
                Instant::now() < limit,
                "still waiting for {what}: {} {:?}",
                self.page().get_view_note(),
                self.lines()
            );
            tick::finish_jobs(&self.gui);
            inspector::receive(&self.gui);
            addons::apply(&self.gui);
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// 讓晚到的結果有機會進來
    pub fn pump_for_a_moment(&self) {
        let start = Instant::now();
        self.wait("a moment", |_| start.elapsed() > Duration::from_millis(300));
    }

    /// 等分頁的請求都做完
    fn settled(&self) {
        self.wait("the tab", |stage| stage.gui.addons.tab.idle());
    }

    /// 選一個資料夾，打開一個分頁
    fn open(&self, folder: &Path, tab: &str) {
        self.gui.select_now(&format!("dir:{}", folder.display()));
        self.wait("the folder", |stage| stage.gui.inspector.borrow().directory().as_deref() == Some(folder));
        addons::tab::select(&self.gui, tab);
        self.settled();
    }

    fn page(&self) -> Inspector<'_> {
        self.window.global::<Inspector<'_>>()
    }

    fn lines(&self) -> Vec<String> {
        self.page().get_view_lines().iter().map(|line| line.text.to_string()).collect()
    }
}

pub fn git(folder: &Path, arguments: &[&str]) {
    let mut command = Command::new("git");
    command.args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(arguments).current_dir(folder);
    assert!(command.status().unwrap().success(), "{arguments:?}");
}

#[test]
fn why_an_action_failed_stays_until_the_next_action() {
    let stage = Stage::new();
    stage.open(&stage.repository("shop"), "git");
    // 沒有訊息、也沒有暫存任何東西
    addons::tab::refresh(&stage.gui, None, Some("commit".to_owned()));
    stage.settled();
    let reason = stage.page().get_external_note();
    assert!(!reason.is_empty());
    addons::tab::refresh(&stage.gui, None, None);
    stage.settled();
    assert_eq!(stage.page().get_external_note(), reason, "a timed reread is not an answer to the user");
    addons::tab::refresh(&stage.gui, None, Some("tree".to_owned()));
    stage.settled();
    assert_eq!(stage.page().get_external_note(), "");
}

#[test]
fn an_open_file_is_reread_in_place_when_it_changes() {
    let stage = Stage::new();
    let folder = stage.repository("shop");
    stage.open(&folder, "files");
    let file = folder.join("a.txt");
    inspector::show_file(&stage.gui, &file, 0);
    stage.wait("the file", |stage| stage.lines() == ["one"]);
    let loaded = stage.page().get_view_loaded();
    fs::write(&file, "one\ntwo\n").unwrap();
    inspector::reload_view(&stage.gui);
    stage.wait("the new text", |stage| stage.lines() == ["one", "two"]);
    // 這個數字變了畫面就會捲回要標的那一行
    assert_eq!(stage.page().get_view_loaded(), loaded);
    // 檔案不見了：說明原因，不留著舊的內容
    fs::remove_file(&file).unwrap();
    inspector::reload_view(&stage.gui);
    stage.wait("the reason", |stage| !stage.page().get_view_note().is_empty());
    assert_eq!(stage.lines().len(), 0);
}

/// markdown 先看排版好的；換成原始碼之後，檔案被改也停在原始碼。連結相對那個檔案，圖自己一塊
#[test]
fn a_markdown_file_opens_formatted_and_stays_where_the_user_put_it() {
    let stage = Stage::new();
    let folder = stage.repository("shop");
    fs::create_dir_all(folder.join("docs")).unwrap();
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='2'><rect width='4' height='2'/></svg>";
    fs::write(folder.join("docs/p.svg"), svg).unwrap();
    let file = folder.join("docs/read.md");
    fs::write(&file, "# Title\n\n![pic](p.svg)\n\nSee [this](../a.txt#top) and [out](/etc/hosts).\n").unwrap();
    stage.open(&folder, "files");
    inspector::show_file(&stage.gui, &file, 0);
    stage.wait("the preview", |stage| stage.page().get_view_preview());
    let blocks = || stage.window.global::<Preview<'_>>().get_blocks().iter().collect::<Vec<_>>();
    assert_eq!(blocks().iter().map(|one| one.kind).collect::<Vec<_>>(), [1, 6, 0]);
    assert_eq!((blocks()[0].text.as_str(), blocks()[1].image.size().width), ("Title", 4));
    assert!(!stage.page().get_view_source());

    inspector::show_source(&stage.gui, true);
    fs::write(&file, "# Other\n").unwrap();
    inspector::reload_view(&stage.gui);
    stage.wait("the new text", |stage| stage.lines() == ["# Other"]);
    assert!(stage.page().get_view_source() && blocks()[0].text == "Other");

    // 指定了行就看那一行的原始碼；別的檔案沒有預覽
    inspector::show_file(&stage.gui, &file, 1);
    stage.wait("the file again", |stage| stage.page().get_view_preview());
    assert!(stage.page().get_view_source());
    fs::write(&file, "[this](../a.txt#top)\n").unwrap();
    inspector::show_file(&stage.gui, &file, 0);
    stage.wait("the link", |stage| stage.lines() == ["[this](../a.txt#top)"]);
    stage.window.global::<Preview<'_>>().invoke_open_link("am-file:0".into());
    stage.wait("the linked file", |stage| stage.lines() == ["one"]);
    assert!(!stage.page().get_view_preview() && !stage.page().get_view_source());
}

#[test]
fn a_diff_of_several_files_can_show_one_at_a_time() {
    let stage = Stage::new();
    let folder = stage.repository("shop");
    for name in ["b.txt", "c.txt"] {
        fs::write(folder.join(name), "new\n").unwrap();
    }
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "-qm", "two"]);
    stage.open(&folder, "files");
    let head = Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&folder).output().unwrap();
    inspector::show_commit(&stage.gui, String::from_utf8(head.stdout).unwrap().trim().to_owned());
    stage.wait("the commit", |stage| stage.lines().iter().filter(|one| *one == "new").count() == 2);
    // 畫面上的按鈕與命令列（`ui single`）都走這裡
    inspector::set_single(&stage.gui, true);
    assert_eq!(stage.lines().iter().filter(|one| *one == "new").count(), 1);
    inspector::set_single(&stage.gui, false);
    assert_eq!(stage.lines().iter().filter(|one| *one == "new").count(), 2);
}

/// 歷史標題上的開關換成所有分支；點線圖裡別的分支的 commit 就看它的改動
#[test]
fn the_graph_of_all_branches_opens_commits() {
    let stage = Stage::new();
    let folder = stage.repository("shop");
    git(&folder, &["checkout", "-qb", "side"]);
    fs::write(folder.join("b.txt"), "aside\n").unwrap();
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "-qm", "on the side"]);
    git(&folder, &["checkout", "-q", "-"]);
    stage.open(&folder, "git");
    let listed = || stage.page().get_external_lower().iter().any(|row| row.text == "on the side");
    assert!(!listed());
    press(&stage.window, "All branches");
    stage.settled();
    assert!(listed());
    press(&stage.window, "on the side");
    stage.wait("the commit", |stage| stage.lines().contains(&"aside".to_owned()));
    press(&stage.window, "All branches");
    stage.settled();
    assert!(!listed());
}

#[test]
fn cleaning_up_from_a_repo_looks_only_there() {
    let stage = Stage::new();
    let folder = stage.repository("shop");
    let key = format!("dir:{}", folder.display());
    stage.window.invoke_row_action(key.into(), "clean-worktrees".into());
    assert_eq!(stage.window.global::<Dialogs<'_>>().get_kind(), DialogKind::Clean);
    assert_eq!(stage.gui.dialog.borrow().cleaning(), Some(&folder));
}

#[test]
fn cards_are_answered_in_place_while_the_list_is_reread() {
    let stage = Stage::new();
    stage.window.window().set_size(LogicalSize::new(1200.0, 700.0));
    let folder = stage.repository("shop");
    let context = stage.gui.context.borrow().clone();
    let propose = |kind: &str, title: &str, options: &[&str]| {
        let options = options.iter().map(|&one| one.to_owned()).collect();
        let wording = Content { title: title.to_owned(), body: "why".to_owned(), options, ..Content::default() };
        approval::add(&context, &folder, kind, wording, None).unwrap().id
    };
    let tested = propose("acceptance:web", "Try it", &[]);
    let asked = propose("question", "Where to?", &["Redis", "Memory"]);
    stage.page().set_right_open(true);
    stage.open(&folder, "approval");
    let find = |id: &str| approval::get(&context, id).unwrap();
    let reread = || {
        addons::tab::refresh(&stage.gui, None, None);
        stage.settled();
    };
    // 一次只留一張，才知道按的是哪一張
    let only = |service: &str| {
        addons::tab::refresh(&stage.gui, None, Some(format!("service:{service}")));
        stage.settled();
    };
    let write = |text: &str| {
        let boxes: Vec<_> = ElementHandle::find_by_element_type_name(&stage.window, "EntryCard")
            .flat_map(|card| card.query_descendants().match_type_name("TextArea").find_all())
            .collect();
        click(&stage.window, center(boxes.first().unwrap()));
        for letter in text.chars() {
            stage.window.window().dispatch_event(WindowEvent::KeyPressed { text: letter.into() });
            stage.window.window().dispatch_event(WindowEvent::KeyReleased { text: letter.into() });
            reread();
        }
    };

    only("question");
    let choice = labelled(&stage.window, "Memory").pop().unwrap();
    click(&stage.window, center(&choice));
    stage.settled();
    write("for now");
    let checked = labelled(&stage.window, "Memory").pop().unwrap().accessible_checked();
    assert_eq!(checked, Some(true), "重讀不會清掉選的");
    press(&stage.window, "Send answer");
    stage.wait("the answer", |_| find(&asked).state != State::Pending);
    let reply = find(&asked).reply.unwrap();
    assert_eq!((reply.picks.as_slice(), reply.comment.as_str()), (&[2][..], "for now"));
    stage.settled();

    only("question");
    only("acceptance");
    write("broken");
    press(&stage.window, "Send back");
    stage.wait("the reason", |_| find(&tested).state != State::Pending);
    assert_eq!(find(&tested).state, State::Rejected);
    assert!(find(&tested).note.contains("broken"), "{:?}", find(&tested));
}

/// 檔案在中間欄改：重讀不蓋掉、換檔案再回來還在、別人改過就不寫
#[test]
fn a_file_from_the_memory_tab_is_edited_in_the_middle() {
    let stage = Stage::new();
    stage.window.window().set_size(LogicalSize::new(1200.0, 700.0));
    let folder = stage.repository("shop");
    let (file, other) = (folder.join("CLAUDE.md"), folder.join("a.txt"));
    fs::write(&file, "one\ntwo\n").unwrap();
    stage.page().set_right_open(true);
    stage.open(&folder, "memory");
    let editor = || stage.window.global::<Editor<'_>>();
    let key = |text: &str| {
        stage.window.window().dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        stage.window.window().dispatch_event(WindowEvent::KeyReleased { text: text.into() });
    };
    let shows = |path: &Path| {
        let wanted = path.to_path_buf();
        stage.wait("the file", |stage| stage.page().get_view_path() == wanted.display().to_string().as_str());
        stage.wait("its text", |stage| stage.window.global::<Editor<'_>>().get_available());
    };
    let row = labelled(&stage.window, "CLAUDE.md").pop().unwrap();
    click(&stage.window, center(&row));
    shows(&file);

    press(&stage.window, "Edit");
    stage.wait("the editor", |_| editor().get_editing());
    // 開始改就在開頭等著打字
    key("n");
    key("e");
    inspector::reload_view(&stage.gui);
    stage.pump_for_a_moment();
    key("w");
    key(" ");
    assert_eq!(editor().get_text(), "new one\ntwo\n");
    assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\n", "按儲存才寫");

    // 去看別的再回來
    inspector::show_file(&stage.gui, &other, 0);
    shows(&other);
    assert!(!editor().get_editing());
    inspector::show_file(&stage.gui, &file, 0);
    shows(&file);
    assert_eq!((editor().get_editing(), editor().get_text().as_str()), (true, "new one\ntwo\n"));

    // Cmd+S 存了繼續改
    let control = SharedString::from(Key::Control);
    stage.window.window().dispatch_event(WindowEvent::KeyPressed { text: control.clone() });
    key("s");
    stage.window.window().dispatch_event(WindowEvent::KeyReleased { text: control });
    stage.wait("the save", |_| fs::read_to_string(&file).unwrap() == "new one\ntwo\n");
    stage.wait("the answer", |_| editor().get_original() == editor().get_text());
    assert!(editor().get_editing());

    key("a");
    fs::write(&file, "theirs\n").unwrap();
    press(&stage.window, "Save");
    stage.wait("the refusal", |_| !editor().get_problem().is_empty());
    assert_eq!((fs::read_to_string(&file).unwrap().as_str(), editor().get_editing()), ("theirs\n", true));
    assert!(editor().get_text().contains('a'));

    press(&stage.window, "Discard changes");
    press(&stage.window, "Edit");
    stage.wait("their text", |_| editor().get_text() == "theirs\n");
    key("x");
    press(&stage.window, "Save");
    stage.wait("the last save", |_| !editor().get_editing());
    assert_eq!(fs::read_to_string(&file).unwrap(), "xtheirs\n");
}
