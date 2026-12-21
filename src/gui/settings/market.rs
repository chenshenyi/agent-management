//! 市集：加入、更新、移除、安裝與解除安裝。要抓網路或建置的在背景做，安裝前先讓使用者確認。

use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _};

use super::super::dialogs::{Confirm, ask_confirm, open};
use super::super::main::view::list;
use super::super::ui::{AppWindow, DialogKind, Dialogs, MarketRow, OfferRow, PermissionRow, Settings};
use super::super::{Gui, addons};
use crate::actions::Context;
use crate::actions::plugins::{self as market, Consent};
use am_market::external::Level;
use am_market::sandbox;

pub fn fill(gui: &Gui, window: &AppWindow) {
    let context = gui.context.borrow();
    let installed = market::by_name(&context);
    let known = market::marketplaces(&context).unwrap_or_default();
    let (mut offers, mut theme_offers) = (Vec::new(), Vec::new());
    for one in &known {
        for listed in market::listed(&context, &one.name).unwrap_or_default() {
            let row = OfferRow {
                installed: installed.contains_key(&listed.name),
                spec: format!("{}@{}", listed.name, one.name).into(),
                description: listed.description.clone().into(),
            };
            if listed.category == "theme" { theme_offers.push(row) } else { offers.push(row) }
        }
    }
    let settings = window.global::<Settings<'_>>();
    settings.set_offers(list(offers));
    settings.set_theme_offers(list(theme_offers));
    let markets = known.iter().map(|one| MarketRow { name: one.name.as_str().into(), url: one.url.as_str().into() });
    settings.set_markets(list(markets.collect()));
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
            ask_confirm(gui, window, ["安裝 plugin", &body, "", "安裝"], Confirm::InstallPlugin);
            open(window, DialogKind::Install);
        }
        Err(problem) => say(window, &problem.to_string()),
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
    start(gui, &window, "安裝中（要建置的話可能幾分鐘）…", move |context| {
        market::install(context, &preview, &consent)
            .map(|()| format!("已安裝 {}", preview.installed.manifest.name))
            .map_err(|problem| problem.to_string())
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    macro_rules! on {
        ($event:ident, |$target:ident, $shown:ident, $argument:ident| $body:expr) => {{
            let $target = Rc::clone(gui);
            window.global::<Settings<'_>>().$event(move |$argument| {
                if let Some($shown) = $target.window.upgrade() {
                    $body;
                }
            });
        }};
    }
    on!(on_add_market, |target, shown, source| {
        let source = source.to_string();
        start(&target, &shown, "抓取市集中…", move |context| {
            market::add(context, &source).map(|name| format!("已加入市集 {name}")).map_err(|one| one.to_string())
        });
    });
    on!(on_update_market, |target, shown, name| {
        let name = name.to_string();
        start(&target, &shown, "更新中…", move |context| {
            market::refresh(context, &name).map(|()| format!("已更新 {name}")).map_err(|one| one.to_string())
        });
    });
    on!(on_remove_market, |target, shown, name| {
        let name = name.to_string();
        start(&target, &shown, "移除中…", move |context| {
            market::remove(context, &name).map(|()| format!("已移除市集 {name}")).map_err(|one| one.to_string())
        });
    });
    on!(on_uninstall_plugin, |target, shown, name| {
        let name = name.to_string();
        start(&target, &shown, "解除安裝中…", move |context| {
            market::uninstall(context, &name).map(|()| format!("已解除安裝 {name}")).map_err(|one| one.to_string())
        });
    });
    on!(on_install_plugin, |target, shown, spec| confirm_install(&target, &shown, &spec));
}
