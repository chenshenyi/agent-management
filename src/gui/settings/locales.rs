//! 「語系」分頁與 plugin 頁上的語言：換 App 的語系、替一個 plugin 選語言、下載或刪掉翻譯。
//! 都走跟命令列一樣的 `actions::locale` 與 `actions::plugins`。

use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, LocaleRow, Settings, TranslationRow};
use crate::actions::plugins::{self as installer, ENGLISH, Kind};
use crate::actions::{Context, locale};
use am_core::locale::{code, tr};
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 語系代號給人看的名稱；裝了那個語系才知道，否則是代號
fn title(known: &[locale::Entry], wanted: &str) -> String {
    known.iter().find(|one| one.code == wanted).map_or_else(|| wanted.to_owned(), |one| one.title.clone())
}

/// App 的語系；停在這一頁時再看哪些 plugin 的翻譯還沒下載（要讀市集）
pub fn fill(gui: &Gui, window: &AppWindow) {
    let context = gui.context.borrow();
    let settings = window.global::<Settings<'_>>();
    let all = locale::list(&context);
    let chosen = locale::chosen(&context);
    // 選的語系不在了（解除安裝、停用）時，用的是英文
    let using = if all.iter().any(|one| one.name == chosen) { &chosen } else { locale::DEFAULT };
    let rows = all.iter().map(|one| LocaleRow {
        id: one.name.as_str().into(),
        title: one.title.as_str().into(),
        code: one.code.as_str().into(),
        current: one.name == using,
        removable: one.name != locale::DEFAULT,
    });
    settings.set_locales(list(rows.collect()));
    let here = settings.get_section() == Kind::Locale.page();
    let missing = if here && code() != ENGLISH { installer::missing(&context, code()) } else { Vec::new() };
    settings.set_untranslated(missing.join(tr(", ")).into());
}

/// 打開的外部 plugin：下拉選單是跟著 App、英文與下載了的；下面列市集有的
pub fn fill_plugin(gui: &Gui, window: &AppWindow, id: &str) {
    let context = gui.context.borrow();
    let settings = window.global::<Settings<'_>>();
    let Some(plugin) = installer::by_name(&context).remove(id) else {
        return;
    };
    let known = locale::list(&context);
    let found = installer::languages_of(&context, &plugin);
    let follow = trf!("Same as the app ({language})", language = title(&known, code()));
    let choices =
        [follow, title(&known, ENGLISH)].into_iter().chain(found.downloaded.iter().map(|one| title(&known, one)));
    settings.set_plugin_languages(list(choices.map(SharedString::from).collect()));
    let index = found.chosen.as_ref().map_or(0, |chosen| {
        // 不在下載的裡面：選了英文，或選的那個被刪了，都是英文
        found.downloaded.iter().position(|one| one == chosen).map_or(1, |at| at + 2)
    });
    settings.set_plugin_language(i32::try_from(index).unwrap_or_default());
    let translations = found.offered.iter().map(|one| TranslationRow {
        code: one.as_str().into(),
        title: title(&known, one).into(),
        downloaded: found.downloaded.contains(one),
    });
    settings.set_translations(list(translations.collect()));
}

/// 換 App 的語系；`write` 套到整個視窗
fn choose(gui: &Gui, window: &AppWindow, name: &str) {
    let change = locale::change_to(&gui.context.borrow(), name);
    let outcome = change.and_then(|found| super::write(gui, &[found]));
    let message = outcome.err().map_or_default(|problem| problem.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
}

/// 替打開的 plugin 選語言；`index` 是下拉選單的位置
fn choose_for_plugin(gui: &Gui, window: &AppWindow, index: i32) {
    let id = window.global::<Settings<'_>>().get_plugin().id;
    let change = {
        let context = gui.context.borrow();
        let downloaded = installer::downloaded(&context, &id);
        let wanted = match usize::try_from(index).unwrap_or_default() {
            0 => None,
            1 => Some(ENGLISH),
            other => downloaded.get(other - 2).map(String::as_str),
        };
        installer::change_language(&context, &id, wanted)
    };
    finish(gui, window, change.and_then(|found| super::write(gui, &[found])), "");
}

/// 下載或刪掉翻譯都只動本機的檔案（市集的複本已經在），不必到背景做
fn translations(gui: &Gui, window: &AppWindow, work: impl FnOnce(&Context) -> Outcome<String>) {
    let done = work(&gui.context.borrow());
    // 空的改動：重讀設定並套到整個視窗
    let outcome = done.and_then(|message| super::write(gui, &[]).map(|()| message));
    match outcome {
        Ok(message) => finish(gui, window, Ok(()), &message),
        Err(problem) => finish(gui, window, Err(problem), ""),
    }
}

/// 重填兩頁並顯示結果
fn finish(gui: &Gui, window: &AppWindow, outcome: Outcome, done: &str) {
    super::plugins::fill(gui, window);
    fill(gui, window);
    let message = outcome.err().map_or_else(|| done.to_owned(), |problem: Problem| problem.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    macro_rules! on {
        ($event:ident, |$target:ident, $shown:ident $(, $argument:ident)*| $body:expr) => {{
            let $target = Rc::clone(gui);
            window.global::<Settings<'_>>().$event(move |$($argument),*| {
                if let Some($shown) = $target.window.upgrade() {
                    $body;
                }
            });
        }};
    }
    on!(on_use_locale, |target, shown, name| choose(&target, &shown, &name));
    on!(on_use_plugin_language, |target, shown, index| choose_for_plugin(&target, &shown, index));
    on!(on_download_translations, |target, shown| {
        translations(&target, &shown, |context| {
            let names = installer::download(context, &[], code())?;
            Ok(trf!("Downloaded translations of {names}", names = names.join(tr(", "))))
        });
    });
    on!(on_set_translation, |target, shown, wanted, on| {
        let id = shown.global::<Settings<'_>>().get_plugin().id.to_string();
        translations(&target, &shown, |context| {
            let names = [id];
            if on {
                installer::download(context, &names, &wanted).map(drop)
            } else {
                installer::discard(context, &names, &wanted)
            }?;
            Ok(if on { tr("Downloaded") } else { tr("Removed") }.to_owned())
        });
    });
}
