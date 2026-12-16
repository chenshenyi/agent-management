//! 把 session 狀態轉成視窗要顯示的資料。

use std::rc::Rc;

use slint::{Model as _, ModelRc, SharedString, VecModel};

use super::ui::{AppWindow, Detail, Row};
use crate::actions::Context;
use crate::session::report::Delivery;
use crate::session::{Session, State};
use crate::system::problem::Outcome;

fn bullets(items: &[String]) -> SharedString {
    items.iter().map(|item| format!("• {item}")).collect::<Vec<_>>().join("\n").into()
}

fn detail(session: &Session, state: State, delivery: Option<Delivery>, log: String) -> Detail {
    let mut detail = Detail {
        id: session.id.as_str().into(),
        title: session.title.as_str().into(),
        state: state.label().into(),
        branch: session.branch.as_str().into(),
        worktree: session.worktree.to_string_lossy().as_ref().into(),
        running: state == State::Running,
        in_terminal: state == State::InTerminal,
        ..Detail::default()
    };
    let Some(delivery) = delivery else {
        detail.summary = log.into();
        return detail;
    };
    if let Some(report) = delivery.report {
        detail.summary = report.summary.into();
        detail.changes = bullets(&report.changes);
        detail.verification = report.verification.into();
        detail.questions = bullets(&report.questions);
        detail.next_steps = bullets(&report.next_steps);
    } else {
        let parts = [delivery.problem, delivery.raw].into_iter().flatten();
        detail.summary = parts.collect::<Vec<_>>().join("\n\n").into();
    }
    detail
}

pub fn show(window: &AppWindow, context: &Context, selected: &str) -> Outcome {
    let mut rows = Vec::new();
    let mut shown = Detail::default();
    for session in context.store.list()? {
        let state = context.store.state(&session.id)?;
        let repository = session.repository.file_name().map(|name| name.to_string_lossy().into_owned());
        rows.push(Row {
            id: session.id.as_str().into(),
            title: session.title.as_str().into(),
            repository: repository.unwrap_or_default().into(),
            state: state.label().into(),
            attention: matches!(state, State::NeedsInput | State::Blocked | State::Failed),
        });
        if session.id == selected {
            let log = if state == State::Failed { context.store.log_tail(&session.id) } else { String::new() };
            shown = detail(&session, state, context.store.delivery(&session.id)?, log);
        }
    }
    // 內容沒變就不換掉清單，捲動位置才不會每秒跳回去
    let current = window.get_rows();
    if current.row_count() != rows.len() || current.iter().zip(&rows).any(|(old, new)| old != *new) {
        window.set_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
    }
    window.set_detail(shown);
    Ok(())
}
