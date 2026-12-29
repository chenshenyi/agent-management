use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, init_no_event_loop};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition, Model as _, SharedString};

use super::{spawn, with_session};
use crate::actions::Context;
use crate::actions::session::{self, trust};
use crate::gui::Gui;
use crate::gui::main::events;
use crate::gui::main::view::list;
use crate::gui::start::{bind, build};
use crate::gui::ui::{AppWindow, DialogKind, Dialogs};
use crate::model::session::Session;

const ROOT: &str = "TRUST_TEST_ROOT";
const STATE: &str = r#"{"projects": {}}"#;

struct Stage {
    gui: Rc<Gui>,
    window: AppWindow,
    state: PathBuf,
    work: PathBuf,
}

impl Stage {
    fn new() -> Self {
        let root = PathBuf::from(env::var_os(ROOT).unwrap());
        let context = Context::at(&root);
        let (state, work) = (context.local.home.join(".claude.json"), root.join("work"));
        for folder in [&context.local.home, &work] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(&state, STATE).unwrap();
        init_no_event_loop();
        let window = AppWindow::new().unwrap();
        window.show().unwrap();
        let gui = build(context, &window).unwrap();
        bind(&window, &gui);
        Self { gui, window, state, work: fs::canonicalize(work).unwrap() }
    }

    /// 不開真的終端機：開的時候留下一個檔案。問對話有沒有開在別處時也不執行真的 claude
    fn fake_terminal(&self) -> PathBuf {
        let opened = self.work.with_file_name("opened");
        let file = self.gui.context.borrow().local.config_file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let terminal = format!("[terminal]\ncommand = [\"/bin/cp\", \"{{script}}\", \"{}\"]\n", opened.display());
        fs::write(file, format!("[claude]\nprogram = \"/usr/bin/true\"\n{terminal}")).unwrap();
        opened
    }

    /// 等背景的一件事做完
    fn settle(&self) {
        let finished = self.gui.jobs.1.recv_timeout(Duration::from_secs(20)).unwrap();
        self.gui.set_busy("");
        finished(&self.gui);
    }

    fn kind(&self) -> DialogKind {
        self.window.global::<Dialogs<'_>>().get_kind()
    }

    fn message(&self) -> String {
        self.window.global::<Dialogs<'_>>().get_message().into()
    }

    fn click(&self, label: &str) {
        let found = ElementHandle::find_by_accessible_label(&self.window, label).next().unwrap();
        let (at, size) = (found.absolute_position(), found.size());
        let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let button = PointerEventButton::Left;
        self.window.window().dispatch_event(WindowEvent::PointerMoved { position });
        self.window.window().dispatch_event(WindowEvent::PointerPressed { position, button });
        self.window.window().dispatch_event(WindowEvent::PointerReleased { position, button });
    }

    fn press(&self, text: impl Into<SharedString>) {
        let text = text.into();
        self.window.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.window.window().dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// 要送一件事：做的時候留下一個檔案
    fn send(&self, name: &str) -> PathBuf {
        let (directory, marker) = (self.work.clone(), self.work.join(name));
        let made = marker.clone();
        let wanted = move |context: &Context| {
            let question = trust::before_starting(context, &directory)?;
            Some((directory, question, String::new()))
        };
        let work = move |_: &Context| {
            fs::write(&made, "").unwrap();
            Ok(())
        };
        assert!(spawn(&self.gui, "x", DialogKind::None, wanted, work, |_, outcome| outcome.unwrap()));
        self.settle();
        marker
    }

    fn trusted(&self) -> bool {
        fs::read_to_string(&self.state).unwrap() != STATE
    }
}

/// 用乾淨的環境另外跑一次：這套測試常在 Claude Code 裡跑，帶著的 `CLAUDECODE` 會讓信任被拒絕
fn run(name: &str, agent: bool) {
    let root = tempfile::tempdir().unwrap();
    let mut command = Command::new(env::current_exe().unwrap());
    command.args(["--ignored", "--exact", &format!("gui::dialogs::trust::tests::{name}")]);
    command.env(ROOT, root.path()).env("HOME", root.path()).env_remove("CLAUDE_CONFIG_DIR").env_remove("CLAUDECODE");
    if agent {
        command.env("CLAUDECODE", "1");
    }
    let output = command.output().unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && said.contains("1 passed"), "{said}");
}

#[test]
fn nothing_is_made_or_trusted_until_the_user_decides() {
    run("cancelling_leaves_everything_as_it_was", false);
}

#[test]
#[ignore = "由上面那個測試在乾淨的環境裡跑"]
fn cancelling_leaves_everything_as_it_was() {
    let stage = Stage::new();
    stage.gui.selected.replace(format!("{}{}", events::DIRECTORY_PREFIX, stage.work.display()));
    events::start(&stage.gui, "", "do it", false);
    stage.settle();
    // 焦點不在按鈕或底下的輸入框上：這些鍵都不算同意
    for key in [Key::Return, Key::Tab, Key::Space, Key::Return] {
        stage.press(key);
    }
    assert!(stage.kind() == DialogKind::Trust && !stage.gui.working.get());
    let shown = stage.window.global::<Dialogs<'_>>().get_trust_folder();
    assert_eq!(Path::new(shown.as_str()), stage.work);
    stage.press(Key::Escape);
    // 回到打到一半的「開啟 session」
    assert!(stage.kind() == DialogKind::Session && !stage.trusted());
    assert_eq!(stage.gui.context.borrow().store.list().unwrap(), []);
}

#[test]
fn trusting_goes_on_with_what_was_asked() {
    run("the_work_waits_for_the_answer", false);
}

#[test]
#[ignore = "由上面那個測試在乾淨的環境裡跑"]
fn the_work_waits_for_the_answer() {
    let stage = Stage::new();
    let marker = stage.send("sent");
    assert!(stage.kind() == DialogKind::Trust && !marker.exists());
    // 看的期間多了會執行東西的設定：不寫，換成新的內容再看一次
    fs::write(stage.work.join(".mcp.json"), r#"{"mcpServers": {"db": {"command": "db"}}}"#).unwrap();
    stage.click("Trust and continue");
    stage.settle();
    assert!(stage.message().contains("changed after you read them"), "{}", stage.message());
    let runs = stage.window.global::<Dialogs<'_>>().get_trust_runs();
    assert_eq!(runs.iter().collect::<Vec<_>>(), [".mcp.json — MCP db: db"]);
    assert!(!marker.exists() && !stage.trusted());

    stage.click("Trust and continue");
    stage.settle();
    assert!(stage.kind() == DialogKind::None && stage.trusted());
    stage.settle();
    assert!(marker.exists());
    // 之後不再問
    assert!(stage.send("again").exists());
}

#[test]
fn a_message_waits_and_a_broken_record_is_explained() {
    run("sending_to_a_session_asks_first", false);
}

#[test]
#[ignore = "由上面那個測試在乾淨的環境裡跑"]
fn sending_to_a_session_asks_first() {
    let stage = Stage::new();
    let made = session::create(&stage.gui.context.borrow(), &stage.work, "t", "").unwrap();
    stage.gui.selected.replace(events::session_key(&made.id));
    let marker = stage.work.join("sent");
    let action = |_: &Context, one: &Session| {
        fs::write(one.directory.join("sent"), &one.id).unwrap();
        Ok(())
    };
    assert!(with_session(&stage.gui, "x", action, |_, ()| ()));
    stage.settle();
    assert!(stage.kind() == DialogKind::Trust && !marker.exists());
    // 看的期間紀錄壞了：說明原因，不當成已經信任
    for broken in ["{\"key\": \"top-secret\"", r#"{"projects": "top-secret"}"#] {
        fs::write(&stage.state, broken).unwrap();
        stage.click("Trust and continue");
        stage.settle();
        let said = stage.message();
        assert!(said.contains("make sense") && !said.contains("top-secret"), "{said}");
        assert_eq!(fs::read_to_string(&stage.state).unwrap(), broken);
        assert!(stage.kind() == DialogKind::Trust && !marker.exists());
    }
    // 選到別的也還是送給原本那一個
    stage.gui.selected.replace(String::new());
    fs::write(&stage.state, STATE).unwrap();
    stage.click("Trust and continue");
    stage.settle();
    stage.settle();
    assert_eq!(fs::read_to_string(&marker).unwrap(), made.id);
    assert!(stage.trusted());
}

#[test]
fn opening_a_terminal_asks_first() {
    run("the_terminal_opens_after_the_answer", false);
}

#[test]
#[ignore = "由上面那個測試在乾淨的環境裡跑"]
fn the_terminal_opens_after_the_answer() {
    let stage = Stage::new();
    let opened = stage.fake_terminal();
    let made = session::create(&stage.gui.context.borrow(), &stage.work, "t", "").unwrap();
    stage.gui.selected.replace(events::session_key(&made.id));
    stage.window.invoke_open();
    stage.settle();
    assert!(stage.kind() == DialogKind::Trust && !opened.exists());
    stage.press(Key::Escape);
    assert!(stage.kind() == DialogKind::None && !opened.exists() && !stage.trusted());

    // 要在終端機確認的照樣開
    stage.window.invoke_open();
    stage.settle();
    stage.click("Confirm in a terminal");
    stage.settle();
    assert!(opened.exists() && !stage.trusted());
    fs::remove_file(&opened).unwrap();

    stage.window.invoke_open();
    stage.settle();
    stage.click("Trust and continue");
    stage.settle();
    // 開終端機的工作這時已經在背景跑，開好了沒有不一定
    assert!(stage.trusted());
    stage.settle();
    assert!(opened.exists() && stage.window.get_sending().is_empty());
    fs::remove_file(&opened).unwrap();
    // 信任過就直接開
    stage.window.invoke_open();
    stage.settle();
    assert!(stage.kind() == DialogKind::None && opened.exists());
}

#[test]
fn a_new_session_in_a_terminal_asks_first() {
    run("nothing_is_made_before_the_terminal_is_allowed", false);
}

#[test]
#[ignore = "由上面那個測試在乾淨的環境裡跑"]
fn nothing_is_made_before_the_terminal_is_allowed() {
    let stage = Stage::new();
    let opened = stage.fake_terminal();
    stage.gui.selected.replace(format!("{}{}", events::DIRECTORY_PREFIX, stage.work.display()));
    events::start(&stage.gui, "", "do it", true);
    stage.settle();
    let made = || stage.gui.context.borrow().store.list().unwrap();
    assert!(stage.kind() == DialogKind::Trust && !opened.exists() && made().is_empty());
    stage.click("Trust and continue");
    stage.settle();
    stage.settle();
    assert!(opened.exists() && stage.trusted());
    let context = stage.gui.context.borrow();
    let made = made().remove(0);
    assert_eq!(context.store.pending(&made.id).as_deref(), Some("do it"));
    // 終端機沒收到時還在清單裡
    let left = session::queue::listing(&context, &made).unwrap();
    assert!(left.held && left.queued.first().is_some_and(|one| one.prompt == "do it"));
}

#[test]
fn a_window_started_by_an_agent_cannot_trust() {
    run("an_agent_is_refused_but_the_terminal_still_works", true);
}

#[test]
#[ignore = "由上面那個測試帶著 CLAUDECODE 跑"]
fn an_agent_is_refused_but_the_terminal_still_works() {
    let stage = Stage::new();
    let marker = stage.send("sent");
    stage.click("Trust and continue");
    stage.settle();
    assert!(stage.message().contains("from inside Claude Code"), "{}", stage.message());
    assert!(!marker.exists() && !stage.trusted());
    stage.click("Confirm in a terminal");
    stage.settle();
    assert!(marker.exists() && !stage.trusted());
}

#[test]
fn the_buttons_stay_in_view_however_much_there_is_to_read() {
    init_no_event_loop();
    let window = AppWindow::new().unwrap();
    window.show().unwrap();
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_trust_folder("/very-long-folder-name".repeat(12).into());
    dialogs.set_trust_about("What it means. ".repeat(20).into());
    dialogs.set_trust_runs(list(vec!["hook Stop: ./x.sh ".repeat(9).into(); 40]));
    dialogs.set_message("It did not work. ".repeat(12).into());
    dialogs.set_kind(DialogKind::Trust);
    let height = window.window().size().to_logical(window.window().scale_factor()).height;
    for label in ["Cancel", "Confirm in a terminal", "Trust and continue"] {
        let button = ElementHandle::find_by_accessible_label(&window, label).next().unwrap();
        let end = button.absolute_position().y + button.size().height;
        assert!(end <= height - 20.0 && button.size().height >= 24.0, "{label} ends at {end} of {height}");
    }
    let area = ElementHandle::find_by_element_type_name(&window, "ScrollView").next().unwrap();
    assert!(area.size().height >= 60.0, "{:?}", area.size());
}
