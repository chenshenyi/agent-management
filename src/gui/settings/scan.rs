//! 語法上色的掃描頁：在背景走訪匯入的資料夾，結果分三區；勾選的一次安裝或解除安裝，做完用同一份結果重新分類。

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::slice;
use std::sync::Arc;

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString};

use super::super::main::view::{list, short, text};
use super::super::ui::{AppWindow, Scan, ScanFile, ScanRow, Settings};
use super::super::{Gui, addons};
use crate::actions::Context;
use crate::actions::inspect;
use crate::actions::plugins::Kind;
use crate::actions::plugins::scan::{self, Language, Report};
use am_core::locale::tr;
use am_core::trf;
use am_highlight::files::Found;

/// 沒有 plugin 的檔案類型最多列幾種
const SHOWN: usize = 100;

/// 走訪的結果與它的分類
type Outcome = Result<(Arc<Found>, Report), String>;

/// 背景做完送回來的
#[derive(Debug)]
pub struct Scanned {
    /// 安裝或解除安裝的結果；只是掃描的話沒有
    pub done: Option<Result<String, String>>,
    pub result: Outcome,
}

/// 最後一次的結果
#[derive(Debug, Default)]
pub struct State(RefCell<Option<(Arc<Found>, Report)>>);

fn classify(context: &Context, found: Arc<Found>) -> Outcome {
    scan::report(context, &found).map(|report| (found, report)).map_err(|one| one.to_string())
}

/// 打開掃描頁並開始掃
pub fn start(gui: &Gui, window: &AppWindow) {
    let page = window.global::<Scan<'_>>();
    page.set_open(true);
    let begun = addons::scan(gui, |context| Scanned {
        done: None,
        result: scan::scan(context).map_err(|one| one.to_string()).and_then(|found| classify(context, Arc::new(found))),
    });
    if begun {
        gui.scan.0.replace(None);
        forget(&page);
        page.set_problem(SharedString::new());
        page.set_warning(SharedString::new());
        page.set_scanning(true);
        window.global::<Settings<'_>>().set_market_busy(true);
    } else if gui.scan.0.borrow().is_none() && !page.get_scanning() {
        page.set_problem(tr("The previous action is still running; wait for it to finish").into());
    }
}

/// 背景做完了
pub fn finished(gui: &Gui, window: &AppWindow, result: Outcome) {
    let page = window.global::<Scan<'_>>();
    page.set_scanning(false);
    match result {
        Ok(found) => {
            gui.scan.0.replace(Some(found));
            page.set_problem(SharedString::new());
            fill(gui, window);
        }
        Err(problem) => page.set_problem(problem.into()),
    }
}

/// 重新掃描不沿用上次的勾選：這次可能沒看完整
fn forget(page: &Scan<'_>) {
    page.set_missing(ModelRc::default());
    page.set_unused(ModelRc::default());
    page.set_viewed(SharedString::new());
}

/// 沒勾的那些；重填後照樣不勾
fn cleared(rows: &ModelRc<ScanRow>) -> BTreeSet<SharedString> {
    rows.iter().filter(|one| !one.picked).map(|one| one.name).collect()
}

fn rows(all: &[Language], before: &ModelRc<ScanRow>, picked: bool) -> ModelRc<ScanRow> {
    let (kept, known) = (cleared(before), before.iter().map(|one| one.name).collect::<BTreeSet<_>>());
    let row = |one: &Language| {
        let name = SharedString::from(one.name.as_str());
        ScanRow {
            picked: if known.contains(&name) { !kept.contains(&name) } else { picked },
            title: one.title.as_str().into(),
            detail: scan::summary(&one.types).into(),
            name,
        }
    };
    list(all.iter().map(row).collect())
}

fn count(rows: &ModelRc<ScanRow>) -> i32 {
    i32::try_from(rows.iter().filter(|one| one.picked).count()).unwrap_or(i32::MAX)
}

/// 照最後一次的結果填三個區塊
pub fn fill(gui: &Gui, window: &AppWindow) {
    let page = window.global::<Scan<'_>>();
    let held = gui.scan.0.borrow();
    // 還在掃或沒掃過
    let Some((_, report)) = held.as_ref() else {
        return;
    };
    let context = gui.context.borrow();
    page.set_missing(rows(&report.missing, &page.get_missing(), true));
    // 沒看完整的話不能說沒用到：預設都不勾
    page.set_unused(rows(&report.unused, &page.get_unused(), report.incomplete.is_empty()));
    page.set_missing_picked(count(&page.get_missing()));
    page.set_unused_picked(count(&page.get_unused()));
    let unsupported = report.unsupported.iter().take(SHOWN).map(|one| ScanRow {
        // 用標籤當名稱：`.run` 與 `run` 是兩種
        name: one.label.as_str().into(),
        title: format!("{} ({})", one.label, one.files).into(),
        detail: trf!("For example {file}", file = short(&context, &one.example)).into(),
        picked: false,
    });
    page.set_unsupported(list(unsupported.collect()));
    page.set_more(i32::try_from(report.unsupported.len().saturating_sub(SHOWN)).unwrap_or(i32::MAX));
    let sources = report.sources.values();
    let sources = sources.map(|one| {
        trf!(
            "From {url}, commit {commit}. Only copies definition files; runs no code.",
            url = one.url,
            commit = one.commit
        )
    });
    page.set_source(sources.collect::<Vec<_>>().join("\n").into());
    page.set_disabled(report.disabled.join(tr(", ")).into());
    page.set_warning(scan::warning(report).unwrap_or_default().into());
    let viewed = page.get_viewed();
    locate(&context, &page, report, &viewed);
}

/// 列出一列（語言 plugin 或檔案類型）的檔案位置；空的或已經不在結果裡就收起來
fn locate(context: &Context, page: &Scan<'_>, report: &Report, name: &str) {
    let language = report.missing.iter().find(|one| one.name == name).map(|one| one.types.as_slice());
    let kind = || report.unsupported.iter().find(|one| one.label == name).map(slice::from_ref);
    let places = language.or_else(kind).map(scan::places);
    page.set_viewed(if places.is_some() { name.into() } else { SharedString::new() });
    let places = places.unwrap_or_default();
    let file = |one: &PathBuf| ScanFile { path: text(one), shown: short(context, one) };
    page.set_files(list(places.paths.iter().map(file).collect()));
    page.set_files_more(i32::try_from(places.more).unwrap_or(i32::MAX));
}

/// 按「查看」：展開這一列的檔案位置，再按一次收起來
fn view(gui: &Gui, window: &AppWindow, name: &str) {
    let page = window.global::<Scan<'_>>();
    if let Some((_, report)) = gui.scan.0.borrow().as_ref() {
        let wanted = if page.get_viewed() == name { "" } else { name };
        locate(&gui.context.borrow(), &page, report, wanted);
    }
}

/// 勾或取消一列；名稱空的是整區
fn pick(window: &AppWindow, missing: bool, name: &str, on: bool) {
    let page = window.global::<Scan<'_>>();
    let rows = if missing { page.get_missing() } else { page.get_unused() };
    for index in 0..rows.row_count() {
        if let Some(mut one) = rows.row_data(index)
            && (name.is_empty() || one.name == name)
        {
            one.picked = on;
            rows.set_row_data(index, one);
        }
    }
    if missing {
        page.set_missing_picked(count(&rows));
    } else {
        page.set_unused_picked(count(&rows));
    }
}

/// 安裝（`missing`）或解除安裝勾著的
fn change(gui: &Gui, window: &AppWindow, missing: bool) {
    let page = window.global::<Scan<'_>>();
    let rows = if missing { page.get_missing() } else { page.get_unused() };
    let names: Vec<String> = rows.iter().filter(|one| one.picked).map(|one| one.name.to_string()).collect();
    let Some((found, report)) = gui.scan.0.borrow().clone() else {
        return;
    };
    let begun = addons::scan(gui, move |context| {
        let shown = names.join(tr(", "));
        let done = if missing {
            scan::install_missing(context, &report, &names).map(|()| trf!("Installed {name}", name = shown))
        } else {
            scan::uninstall_unused(context, &report, &names).map(|()| trf!("Uninstalled {names}", names = shown))
        };
        Scanned { done: Some(done.map_err(|one| one.to_string())), result: classify(context, found) }
    });
    if begun {
        let settings = window.global::<Settings<'_>>();
        settings.set_market_busy(true);
        settings.set_message(if missing { tr("Installing…") } else { tr("Uninstalling…") }.into());
    }
}

/// 命令列的 `ui scan-languages`：到語法上色頁再開始掃
pub fn open(gui: &Gui) {
    super::show(gui, None, Some(Kind::Highlight.page()), None, None);
    if let Some(window) = gui.window.upgrade()
        && window.global::<Settings<'_>>().get_section() == Kind::Highlight.page()
    {
        start(gui, &window);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Scan<'_>>();
    let weak = window.as_weak();
    page.on_pick(move |missing, name, on| {
        if let Some(shown) = weak.upgrade() {
            pick(&shown, missing, &name, on);
        }
    });
    let viewing = Rc::clone(gui);
    page.on_view(move |name| {
        if let Some(shown) = viewing.window.upgrade() {
            view(&viewing, &shown, &name);
        }
    });
    let revealing = Rc::clone(gui);
    page.on_reveal(move |path| {
        if let Some(shown) = revealing.window.upgrade() {
            let problem = inspect::reveal(Path::new(path.as_str())).err();
            let message = problem.map_or_default(|one| one.to_string());
            shown.global::<Settings<'_>>().set_message(message.into());
        }
    });
    macro_rules! on {
        ($event:ident, |$target:ident, $shown:ident| $body:expr) => {{
            let $target = Rc::clone(gui);
            page.$event(move || {
                if let Some($shown) = $target.window.upgrade() {
                    $body;
                }
            });
        }};
    }
    on!(on_start, |target, shown| start(&target, &shown));
    on!(on_install, |target, shown| change(&target, &shown, true));
    on!(on_uninstall, |target, shown| change(&target, &shown, false));
}

#[cfg(test)]
mod tests {
    use i_slint_backend_testing::init_no_event_loop;

    use super::{AppWindow, Language, Scan, count, forget, pick, rows};
    use slint::ComponentHandle as _;

    #[test]
    fn ticks_survive_a_refill_but_not_a_new_scan() {
        init_no_event_loop();
        let window = AppWindow::new().unwrap();
        let page = window.global::<Scan<'_>>();
        let language = |name: &str| Language {
            name: name.to_owned(),
            title: name.to_owned(),
            spec: String::new(),
            types: Vec::new(),
        };
        let all = [language("a"), language("b")];
        page.set_unused(rows(&all, &page.get_unused(), true));
        pick(&window, false, "a", false);
        assert_eq!(page.get_unused_picked(), 1);
        // 裝好或移除後重新分類：取消的還是取消
        page.set_unused(rows(&all, &page.get_unused(), true));
        assert_eq!(count(&page.get_unused()), 1);
        // 重新掃描卻沒看完整：都不勾
        forget(&page);
        page.set_unused(rows(&all, &page.get_unused(), false));
        assert_eq!(count(&page.get_unused()), 0);
    }
}
