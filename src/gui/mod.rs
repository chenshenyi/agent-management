//! 視窗：定時重讀 session 狀態，事件呼叫 `actions/`。

mod ui;
mod view;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle as _, PlatformError, SharedString, Timer, TimerMode, Weak};

use crate::actions::{Context, create, open, remove, run as headless};
use crate::session::Session;
use crate::system::problem::{Outcome, Problem};
use ui::AppWindow;

const REFRESH: Duration = Duration::from_secs(1);

struct Gui {
    context: Context,
    window: Weak<AppWindow>,
    selected: RefCell<String>,
}

impl Gui {
    fn refresh(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if let Err(problem) = view::show(&window, &self.context, &self.selected.borrow()) {
            window.set_message(problem.to_string().into());
        }
    }

    fn select(&self, id: &str) {
        id.clone_into(&mut self.selected.borrow_mut());
        if let Some(window) = self.window.upgrade() {
            window.set_message(SharedString::new());
        }
        self.refresh();
    }

    /// 顯示動作的結果（失敗原因），回傳是否成功
    fn report(&self, outcome: Outcome) -> bool {
        let succeeded = outcome.is_ok();
        if let Some(window) = self.window.upgrade() {
            let message = outcome.err().map_or_else(String::new, |problem| problem.to_string());
            window.set_message(message.into());
        }
        self.refresh();
        succeeded
    }

    fn with_selected(&self, action: impl FnOnce(&Context, &Session) -> Outcome) -> bool {
        let id = self.selected.borrow().clone();
        self.report(self.context.store.find(&id).and_then(|session| action(&self.context, &session)))
    }

    fn create(&self, repository: &str, title: &str, prompt: &str) {
        let created = create::create(&self.context, Path::new(repository), title, prompt);
        let id = created.as_ref().map(|session| session.id.clone()).ok();
        if self.report(created.map(drop))
            && let Some(id) = id
        {
            if let Some(window) = self.window.upgrade() {
                window.invoke_created();
            }
            self.select(&id);
        }
    }

    fn send(&self, prompt: &str) {
        if self.with_selected(|context, session| headless::start(context, session, prompt))
            && let Some(window) = self.window.upgrade()
        {
            window.invoke_sent();
        }
    }

    fn remove(&self) {
        if self.with_selected(|context, session| remove::remove(context, session, true, false).map(drop)) {
            self.select("");
        }
    }
}

pub fn run(context: Context) -> Outcome {
    let failed = |error: PlatformError| Problem::Fatal(format!("無法開視窗：{error}"));
    let window = AppWindow::new().map_err(failed)?;
    let gui = Rc::new(Gui { context, window: window.as_weak(), selected: RefCell::default() });
    bind(&window, &gui);
    gui.refresh();

    let timer = Timer::default();
    let ticking = Rc::clone(&gui);
    timer.start(TimerMode::Repeated, REFRESH, move || ticking.refresh());
    window.run().map_err(failed)
}

fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let selecting = Rc::clone(gui);
    window.on_select(move |id| selecting.select(&id));
    let creating = Rc::clone(gui);
    window.on_create(move |repository, title, prompt| creating.create(&repository, &title, &prompt));
    window.on_pick_repository(|| {
        rfd::FileDialog::new()
            .pick_folder()
            .map_or_else(SharedString::new, |path| SharedString::from(path.to_string_lossy().as_ref()))
    });
    let opening = Rc::clone(gui);
    window.on_open(move || {
        opening.with_selected(|context, session| open::open(context, session, true));
    });
    let stopping = Rc::clone(gui);
    window.on_stop(move || {
        stopping.with_selected(open::stop);
    });
    let sending = Rc::clone(gui);
    window.on_send(move |prompt| sending.send(&prompt));
    let removing = Rc::clone(gui);
    window.on_remove(move || removing.remove());
}
