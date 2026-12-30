//! 市集：加入、更新、移除、安裝與解除安裝。要抓網路或建置的在背景做，安裝前先讓使用者確認。

use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::dialogs::{Confirm, ask_confirm, open};
use super::super::main::view::list;
use super::super::ui::{AppWindow, DialogKind, Dialogs, MarketRow, OfferGroup, OfferRow, PermissionRow, Settings};
use super::super::{Gui, addons};
use super::plugins;
use crate::actions::Context;
use crate::actions::plugins::{self as market, Consent, Kind};
use am_core::locale::tr;
use am_core::trf;
use am_market::external::Level;
use am_market::sandbox;

/// 市集清單、打開的那個市集，與目前分頁那一類還沒裝的
pub fn fill(gui: &Gui, window: &AppWindow) {
    let context = gui.context.borrow();
    let installed = market::by_name(&context);
    let known = market::marketplaces(&context).unwrap_or_default();
    let settings = window.global::<Settings<'_>>();
    let page = settings.get_section();
    let opened = settings.get_market();
    let shown = known.iter().find(|one| one.name == opened.as_str());
    let url = shown.map(|one| one.url.clone());
    settings.set_market_gone(shown.is_some_and(market::gone));
    // 打開的市集被移除了就回清單
    if url.is_none() {
        settings.set_market(SharedString::new());
    }
    let mut offers = plugins::removed(&context.config.plugins, &page);
    let mut groups = Kind::ALL.map(|kind| (kind, Vec::new()));
    for one in &known {
        for listed in market::listed(&context, &one.name).unwrap_or_default() {
            let found = installed.get(&listed.name);
            let kind = Kind::of_category(&listed.category);
            let row = OfferRow {
                // 別的市集的同名 plugin 不算：解除安裝會刪錯
                installed: found.is_some_and(|have| have.marketplace == one.name),
                spec: format!("{}@{}", listed.name, one.name).into(),
                name: listed.name.into(),
                description: listed.description.into(),
                builtin: false,
            };
            if found.is_none() && kind.page() == page.as_str() {
                offers.push(row.clone());
            }
            if one.name == opened.as_str()
                && let Some((_, rows)) = groups.iter_mut().find(|(wanted, _)| *wanted == kind)
            {
                rows.push(row);
            }
        }
    }
    settings.set_offers(list(offers));
    let groups = groups.into_iter().filter(|(_, rows)| !rows.is_empty());
    let groups = groups.map(|(kind, rows)| OfferGroup { title: kind.title().into(), offers: list(rows) });
    settings.set_market_groups(list(groups.collect()));
    settings.set_market_url(url.unwrap_or_default().into());
    let official = known.iter().find(|one| one.name == market::OFFICIAL);
    settings.set_official(official.map_or("", |one| one.name.as_str()).into());
    settings.set_official_url(official.map_or("", |one| one.url.as_str()).into());
    settings.set_official_gone(official.is_some_and(market::gone));
    let others = known.iter().filter(|one| !market::official(one));
    let markets = others.map(|one| MarketRow {
        name: one.name.as_str().into(),
        url: one.url.as_str().into(),
        gone: market::gone(one),
    });
    settings.set_markets(list(markets.collect()));
}

/// 打開一個市集（空的回清單）
pub fn open_market(gui: &Gui, window: &AppWindow, name: &str) {
    window.global::<Settings<'_>>().set_market(name.into());
    fill(gui, window);
}

/// 解除安裝一個或幾個，在背景做
fn uninstall(gui: &Gui, window: &AppWindow, names: Vec<String>) {
    start(gui, window, tr("Uninstalling…"), move |context| {
        market::uninstall(context, &names)
            .map(|()| trf!("Uninstalled {names}; the data they saved is kept", names = names.join(tr(", "))))
            .map_err(|one| one.to_string())
    });
}

fn say(window: &AppWindow, message: &str) {
    window.global::<Settings<'_>>().set_message(message.into());
}

fn start(
    gui: &Gui,
    window: &AppWindow,
    doing: &str,
    work: impl FnOnce(&Context) -> Result<String, String> + Send + 'static,
) {
    if addons::run(gui, work) {
        window.global::<Settings<'_>>().set_market_busy(true);
        say(window, doing);
    }
}

/// 安裝前：讀出來源與 commit 給使用者看
fn confirm_install(gui: &Gui, window: &AppWindow, spec: &str) {
    let preview = market::preview(&gui.context.borrow(), spec);
    match preview {
        Ok(found) => {
            let body = found.lines().join("\n");
            let permissions = found.installed.manifest.permissions.iter().map(|one| PermissionRow {
                id: one.as_str().into(),
                label: sandbox::describe(one).unwrap_or_else(|| one.clone()).into(),
                granted: false,
            });
            let dialogs = window.global::<Dialogs<'_>>();
            dialogs.set_permissions(list(permissions.collect()));
            dialogs.set_trust_required(found.installed.manifest.level == Level::Full);
            dialogs.set_trusted(false);
            gui.addons.pending.replace(Some(found));
            ask_confirm(gui, window, [tr("Install extension"), &body, "", tr("Install")], Confirm::InstallPlugin);
            open(window, DialogKind::Install);
        }
        Err(problem) => {
            // 從書籤的詢問過來時人不在設定頁
            say(window, &problem.to_string());
            gui.say(&problem.to_string());
        }
    }
}

/// 原本內建的書籤搬到市集了：問要不要裝回來
pub fn offer_bookmarks(gui: &Gui, window: &AppWindow) {
    let texts = [
        tr("Bookmarks is now an extension"),
        tr("Your bookmarks are kept. Before anything is installed you see its source and choose its permissions."),
        "",
        tr("Continue…"),
    ];
    ask_confirm(gui, window, texts, Confirm::OfferBookmarks);
}

/// 要看：市集抓到的可能還是舊的，先更新再開預覽
pub fn offer_confirmed(gui: &Gui, window: &AppWindow) {
    gui.addons.offered.set(true);
    let started = addons::run(gui, |context| {
        market::refresh(context, market::OFFICIAL).map(|()| String::new()).map_err(|one| one.to_string())
    });
    if started {
        gui.say(tr("Updating…"));
    } else {
        show_offered(gui, window);
    }
}

/// 市集更新完（更新失敗也照抓到的那一份）：開書籤的安裝預覽
pub fn show_offered(gui: &Gui, window: &AppWindow) {
    if gui.addons.offered.replace(false) {
        confirm_install(gui, window, &format!("bookmarks@{}", market::OFFICIAL));
    }
}

/// 使用者確認了
pub fn install(gui: &Gui) {
    let Some(preview) = gui.addons.pending.take() else {
        return;
    };
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let trust = window.global::<Dialogs<'_>>().get_trusted();
    let granted: Vec<String> = window
        .global::<Dialogs<'_>>()
        .get_permissions()
        .iter()
        .filter(|one| one.granted)
        .map(|one| one.id.to_string())
        .collect();
    let consent = Consent { granted, trust };
    start(gui, &window, tr("Installing (building can take a few minutes)…"), move |context| {
        market::install(context, &preview, &consent)
            .map(|()| trf!("Installed {name}", name = preview.installed.manifest.name))
            .map_err(|problem| problem.to_string())
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let settings = window.global::<Settings<'_>>();
    on!(gui, settings, on_add_market, |target, shown, source| {
        let source = source.to_string();
        start(&target, &shown, tr("Fetching the marketplace…"), move |context| {
            market::add(context, &source)
                .map(|name| trf!("Added marketplace {name}", name))
                .map_err(|one| one.to_string())
        });
    });
    on!(gui, settings, on_update_market, |target, shown, name| {
        let name = name.to_string();
        start(&target, &shown, tr("Updating…"), move |context| {
            market::refresh(context, &name).map(|()| trf!("Updated {name}", name)).map_err(|one| one.to_string())
        });
    });
    on!(gui, settings, on_remove_market, |target, shown, name| {
        let name = name.to_string();
        start(&target, &shown, tr("Removing…"), move |context| {
            market::remove(context, &name)
                .map(|()| trf!("Removed marketplace {name}", name))
                .map_err(|one| one.to_string())
        });
    });
    on!(gui, settings, on_move_market, |target, shown, name, source| {
        let (name, source) = (name.to_string(), source.to_string());
        start(&target, &shown, tr("Fetching the marketplace…"), move |context| {
            market::relocate(context, &name, &source)
                .map(|url| trf!("Marketplace {name} is now at {url}", name, url))
                .map_err(|one| one.to_string())
        });
    });
    on!(gui, settings, on_uninstall_plugin, |target, shown, name| uninstall(&target, &shown, vec![name.to_string()]));
    on!(gui, settings, on_open_market, |target, shown, name| open_market(&target, &shown, &name));
    on!(gui, settings, on_uninstall_picked, |target, shown| {
        let names = plugins::picked(&shown.global::<Settings<'_>>()).into_iter().collect();
        plugins::pick(&shown, None, false);
        uninstall(&target, &shown, names);
    });
    on!(gui, settings, on_install_plugin, |target, shown, spec| confirm_install(&target, &shown, &spec));
}
