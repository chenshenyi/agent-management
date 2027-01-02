//! 匯入 Safari cookie 的對話框。只有使用者在這裡按下「匯入」才去讀；命令列只能把它打開。

use std::rc::{Rc, Weak};

use slint::ComponentHandle as _;

use super::{notice, reload, with_browser};
use crate::actions::Context;
use crate::actions::web::safari::{self, Failure, PLUGIN};
use crate::gui::ui::{AppWindow, DialogKind, Dialogs, Web};
use crate::gui::{Gui, dialogs, inspector};
use am_core::locale::tr;
use am_core::trn;
use am_webview::Cookie;

/// 打開對話框，先填好 `sites`；開著別的對話框時不蓋上去
pub fn ask(gui: &Gui, window: &AppWindow, sites: &str) {
    if !gui.context.borrow().enabled(PLUGIN) {
        return gui.say(tr("The Safari cookies extension was removed"));
    }
    if window.global::<Dialogs<'_>>().get_kind() != DialogKind::None {
        return;
    }
    let page = window.global::<Web<'_>>();
    page.set_sites(sites.into());
    page.set_denied(false);
    dialogs::open(window, DialogKind::Cookies);
}

fn failed(gui: &Gui, failure: &Failure) {
    if let Some(window) = gui.window.upgrade() {
        window.global::<Web<'_>>().set_denied(matches!(failure, Failure::Denied(_)));
        window.global::<Dialogs<'_>>().set_message(failure.text().into());
    }
}

fn store(gui: &Gui, cookies: &[Cookie]) {
    let me = Weak::clone(&gui.me);
    with_browser(gui, |browser| {
        browser.import(cookies, move |count| {
            if let Some(strong) = me.upgrade() {
                notice(&strong, &trn!(count = count, "Imported {count} cookie" | "Imported {count} cookies"));
                reload(&strong);
            }
        });
    });
}

fn confirmed(gui: &Gui, window: &AppWindow) {
    let sites = match safari::sites(&window.global::<Web<'_>>().get_sites()) {
        Ok(sites) => sites,
        Err(problem) => return failed(gui, &Failure::Other(problem)),
    };
    gui.spawn(
        tr("Importing…"),
        move |context: &Context| safari::read(context, &sites),
        |done, found| match found {
            Ok(cookies) => {
                if let Some(shown) = done.window.upgrade() {
                    dialogs::close(&shown);
                }
                store(done, &cookies);
            }
            Err(failure) => failed(done, &failure),
        },
    );
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Web<'_>>();
    let importing = Rc::clone(gui);
    page.on_import_confirmed(move || {
        if let Some(shown) = importing.window.upgrade() {
            confirmed(&importing, &shown);
        }
    });
    let copying = Rc::clone(gui);
    page.on_copy_folder(move || {
        let folder = safari::folder(&copying.context.borrow());
        inspector::copy_text(&copying, &folder.display().to_string());
    });
    let opening = Rc::clone(gui);
    page.on_open_privacy(move || {
        if let Err(problem) = safari::open_privacy() {
            opening.say(&problem.to_string());
        }
    });
}
