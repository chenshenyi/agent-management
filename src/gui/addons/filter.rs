//! 外部 plugin 提供的側欄篩選：選了才問，問到的結果留著給背景重讀側欄時用。

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use super::super::Gui;
use super::{ask_when_due, host, installed, market};
use crate::actions::filter::{Choice, PLUGIN, SECTION_PLUGIN};
use am_market::external::Extension;
use am_plugin::{Method, Response, Target};

/// 問過的結果與側欄上全部的 repo、worktree（篩選時問的範圍，不是篩過的）
#[derive(Debug, Default)]
pub struct State {
    found: RefCell<BTreeMap<String, BTreeSet<PathBuf>>>,
    targets: RefCell<Vec<Target>>,
}

impl State {
    pub fn found(&self) -> BTreeMap<String, BTreeSet<PathBuf>> {
        self.found.borrow().clone()
    }

    pub fn targets(&self) -> Vec<Target> {
        self.targets.borrow().clone()
    }

    pub fn set_targets(&self, targets: Vec<Target>) {
        self.targets.replace(targets);
    }
}

/// 啟用中、提供篩選的外部 plugin 在選單上的項目
pub fn choices(gui: &Gui) -> Vec<Choice> {
    let context = gui.context.borrow();
    let all = installed(gui);
    let wanted = all
        .iter()
        .filter(|one| one.manifest.contributes.contains(&Extension::Filter) && market::active(&context, &all, one));
    wanted
        .map(|one| Choice {
            key: format!("{PLUGIN}{}", one.manifest.name),
            label: one.manifest.title.clone(),
            section: SECTION_PLUGIN,
        })
        .collect()
}

/// 約每秒一次：選了的篩選到時間就重問；沒選的結果丟掉
pub fn poll(gui: &Gui) {
    let selected = gui.filters.borrow().clone();
    let all = installed(gui);
    let context = gui.context.borrow().clone();
    gui.addons.filter.found.borrow_mut().retain(|name, _| selected.contains(&format!("{PLUGIN}{name}")));
    if gui.addons.filter.targets.borrow().is_empty() {
        return;
    }
    for one in all.iter().filter(|one| {
        one.manifest.contributes.contains(&Extension::Filter)
            && selected.contains(&format!("{PLUGIN}{}", one.manifest.name))
            && market::active(&context, &all, one)
    }) {
        let name = one.manifest.name.clone();
        ask_when_due(
            gui,
            &name,
            host::external(context.clone(), one.clone(), Arc::clone(&gui.addons.pool)),
            Method::Filter,
        );
    }
}

/// plugin 回答了：變了才重讀側欄
pub fn answered(gui: &Gui, name: &str, response: &Response) {
    let paths: BTreeSet<PathBuf> = response.matches.iter().map(PathBuf::from).collect();
    let changed = gui.addons.filter.found.borrow().get(name) != Some(&paths);
    if changed {
        gui.addons.filter.found.borrow_mut().insert(name.to_owned(), paths);
        gui.refresh();
    }
}
