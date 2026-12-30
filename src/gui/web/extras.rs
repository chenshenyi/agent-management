//! 網頁工具列上 extension 加的按鈕：照裝好的排出來，按了把目前這一頁交給它。

use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::{Shown, note};
use crate::actions::Context;
use crate::actions::plugins::{self, Installed};
use crate::actions::web::{self, bookmarks};
use crate::gui::ui::{Web as Page, WebExtra};
use crate::gui::{Gui, addons, inspector};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Method, Query};

/// 工具列上 extension 的按鈕：代號開頭，後面是 `<extension>/<按鈕>`
pub(super) const EXTRA: &str = "extension:";

/// 照裝好且在用的 extension 排出工具列上多的按鈕
pub fn extras(gui: &Gui, installed: &[Installed]) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let mut found = Vec::new();
    for one in installed.iter().filter(|one| gui.enabled(&one.manifest.name)) {
        found.extend(one.manifest.web_actions.iter().map(|action| WebExtra {
            name: format!("{}/{}", one.manifest.name, action.id).into(),
            title: one.messages.get(&action.title).unwrap_or(&action.title).into(),
            icon: action.icon.as_str().into(),
        }));
    }
    window.global::<Page<'_>>().set_extras(ModelRc::new(VecModel::from(found)));
}

/// 按了 extension 的按鈕：把目前這一頁交給它
pub(super) fn extra(gui: &Gui, wanted: &str) {
    let Some(directory) = inspector::selected_directory(gui) else {
        return gui.say(&web::nothing_open().to_string());
    };
    let Some((name, id)) = wanted.split_once('/').map(|(name, id)| (name.to_owned(), id.to_owned())) else {
        return;
    };
    let Shown { address, title, .. } = gui.web.shown.borrow().clone();
    let query = Query {
        directory: Some(directory),
        action: Some(id),
        item: Some(address),
        input: Some(title),
        ..Query::default()
    };
    let work = move |context: &Context| -> Outcome<String> {
        let Some(plugin) = plugins::by_name(context).remove(&name) else {
            return Err(Problem::Refused(trf!("{name} is not installed", name)));
        };
        let mut found = plugins::ask(context, &plugin, Method::Web.name(), &query).map_err(Problem::Fatal)?;
        if !found.error.is_empty() {
            return Err(Problem::Refused(found.error));
        }
        plugins::perform(context, &mut found)?;
        Ok(found.message)
    };
    gui.spawn(tr("Saving…"), work, |done, outcome| {
        note(done, &outcome.unwrap_or_else(|problem| problem.to_string()));
        addons::tab::refresh(done, None, None);
    });
}

/// 把目前這一頁存到它所在的資料夾
pub(super) fn bookmark(gui: &Gui) {
    let Some(directory) = inspector::selected_directory(gui) else {
        return gui.say(&web::nothing_open().to_string());
    };
    let Shown { address, title, .. } = gui.web.shown.borrow().clone();
    let work = move |context: &Context| -> Outcome<String> {
        let made = bookmarks::add(context, &directory, &title, &address)?;
        let folder = made.directory.file_name().unwrap_or_default().to_string_lossy();
        Ok(trf!("Bookmarked in {folder}", folder))
    };
    gui.spawn(tr("Saving…"), work, |done, outcome| {
        note(done, &outcome.unwrap_or_else(|problem| problem.to_string()));
        addons::tab::refresh(done, None, None);
    });
}
