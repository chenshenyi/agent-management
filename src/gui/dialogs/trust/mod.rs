//! 送出前先看 Claude Code 信不信任那個資料夾：還沒的話先問，使用者決定之前什麼都不建立、不送出。
//! 信任後（或選了終端機）接著做原本要做的事，不用重打。

use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::{check, close, open};
use crate::actions::Context;
use crate::actions::session::open as terminal;
use crate::actions::session::trust::{self, Question};
use crate::gui::Gui;
use crate::gui::main::events::{find_session, report};
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, DialogKind, Dialogs, TrustAnswer};
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::Outcome;

/// 等著使用者決定的那件事
pub struct Pending {
    directory: PathBuf,
    question: Question,
    /// 信任後或改用終端機時接著做的事
    go: Box<dyn FnOnce(&Gui)>,
    /// 取消後回到哪個對話框，打到一半的才不會不見
    back: DialogKind,
}

impl fmt::Debug for Pending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pending").field("question", &self.question).finish_non_exhaustive()
    }
}

/// 背景做完的結果：做了，或要先問（`work` 還沒做）
enum Step<T, W> {
    Done(Outcome<T>),
    Ask { directory: PathBuf, question: Question, sending: String, work: W },
}

/// 要送去哪裡：資料夾、要先問的內容，與是哪個 session（還沒建立是空的）
pub type Wanted = (PathBuf, Question, String);

/// 跟 `Gui::spawn` 一樣在背景做 `work`，但先看 `wanted`：有要問的就先問，`work` 等使用者決定才做
pub fn spawn<T: Send + 'static>(
    gui: &Gui,
    label: &str,
    back: DialogKind,
    wanted: impl FnOnce(&Context) -> Option<Wanted> + Send + 'static,
    work: impl FnOnce(&Context) -> Outcome<T> + Send + 'static,
    then: impl FnOnce(&Gui, Outcome<T>) + Send + 'static,
) -> bool {
    let again = label.to_owned();
    let step = move |context: &Context| match wanted(context) {
        Some((directory, question, sending)) => Step::Ask { directory, question, sending, work },
        None => Step::Done(work(context)),
    };
    gui.spawn(label, step, move |done, step| match step {
        Step::Done(outcome) => then(done, outcome),
        Step::Ask { directory, question, sending, work: waiting } => {
            let go = Box::new(move |later: &Gui| {
                if later.spawn(&again, waiting, then)
                    && let Some(window) = later.window.upgrade()
                {
                    window.set_sending(sending.into());
                }
            });
            ask(done, Pending { directory, question, go, back });
        }
    })
}

/// 交給 `id` 那個 session，沒指定就給 `top` 最上面的（沒有就新開）
pub fn before_delivering(context: &Context, top: &Path, id: Option<&str>) -> Option<Wanted> {
    let receiver = match id {
        Some(id) => Some(context.store.find(id).ok()?),
        None => context.store.list().ok()?.into_iter().find(|one| one.directory == top),
    };
    match receiver {
        Some(session) => before_sending(context, session),
        None => Some((top.to_path_buf(), trust::before_starting(context, top)?, String::new())),
    }
}

fn before_sending(context: &Context, session: Session) -> Option<Wanted> {
    let question = trust::before_sending(context, &session)?;
    Some((session.directory, question, session.id))
}

/// 對選到的 session 送東西（跟 `with_session` 一樣），先確認它的資料夾
pub fn with_session<T: Send + 'static>(
    gui: &Gui,
    label: &str,
    action: impl FnOnce(&Context, &Session) -> Outcome<T> + Send + 'static,
    then: impl FnOnce(&Gui, T) + Send + 'static,
) -> bool {
    let selected = gui.selected.borrow().clone();
    let same = selected.clone();
    let wanted = move |context: &Context| before_sending(context, find_session(context, &same).ok()?);
    let work = move |context: &Context| action(context, &find_session(context, &selected)?);
    spawn(gui, label, DialogKind::None, wanted, work, move |done, outcome| {
        if let Some(value) = report(done, outcome) {
            then(done, value);
        }
    })
}

/// 在終端機接手選到的 session，先確認它的資料夾：Claude Code 自己的提示預設停在「離開」，按 Enter 就關掉了
pub fn open_terminal(gui: &Gui) {
    let selected = gui.selected.borrow().clone();
    let same = selected.clone();
    // 沒有送出什麼，送出鈕不必轉圈
    let wanted = move |context: &Context| {
        before_sending(context, find_session(context, &same).ok()?)
            .map(|(directory, question, _)| (directory, question, String::new()))
    };
    let work = move |context: &Context| terminal::open(context, &find_session(context, &selected)?, true);
    spawn(gui, tr("Opening…"), DialogKind::None, wanted, work, |done, outcome| {
        report(done, outcome);
    });
}

fn show(window: &AppWindow, question: &Question) {
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_trust_folder(question.folder.display().to_string().into());
    dialogs.set_trust_about(question.about().into());
    dialogs.set_trust_runs(list(question.runs.iter().map(SharedString::from).collect()));
}

fn ask(gui: &Gui, pending: Pending) {
    if let Some(window) = gui.window.upgrade() {
        show(&window, &pending.question);
        gui.dialog.borrow_mut().trust = Some(pending);
        open(&window, DialogKind::Trust);
    }
}

fn take(gui: &Gui) -> Option<Pending> {
    gui.dialog.borrow_mut().trust.take()
}

/// 記下信任再接著做；記不下來就留著對話框說明原因，內容變了就換成新的讓使用者再看一次
fn accept(gui: &Gui) {
    let Some((directory, seen)) =
        gui.dialog.borrow().trust.as_ref().map(|one| (one.directory.clone(), one.question.clone()))
    else {
        return;
    };
    let work = move |context: &Context| {
        let outcome = trust::accept(context, &directory, &seen);
        let now = outcome.is_err().then(|| trust::question(context, &directory).ok()?).flatten();
        (outcome, now)
    };
    gui.spawn(tr("Working…"), work, |done, (outcome, now)| {
        let Some(window) = done.window.upgrade() else {
            return;
        };
        if check(&window, outcome).is_some() {
            done.completion.forget();
            close(&window);
            if let Some(pending) = take(done) {
                (pending.go)(done);
            }
        } else if let Some(now) = now
            && let Some(pending) = done.dialog.borrow_mut().trust.as_mut()
        {
            show(&window, &now);
            pending.question = now;
        }
    });
}

fn answer(gui: &Gui, window: &AppWindow, answer: TrustAnswer) {
    if answer == TrustAnswer::Trust {
        return accept(gui);
    }
    let Some(pending) = take(gui) else {
        return close(window);
    };
    if answer == TrustAnswer::Terminal {
        close(window);
        (pending.go)(gui);
    } else {
        open(window, pending.back);
        if pending.back == DialogKind::None {
            window.invoke_focus_reply();
        }
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let target = Rc::clone(gui);
    window.global::<Dialogs<'_>>().on_answer_trust(move |chosen| {
        if let Some(shown) = target.window.upgrade() {
            answer(&target, &shown, chosen);
        }
    });
}

#[cfg(test)]
mod tests;
