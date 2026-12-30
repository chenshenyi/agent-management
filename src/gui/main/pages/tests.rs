//! 兩個清單頁在真的視窗裡走一遍。

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, Model as _, VecModel};

use super::super::super::flow_tests::{Stage, git};
use super::super::super::layout_tests::find::{labelled, press};
use super::super::super::ui::{Inspector, Overview, PastRow, Waiting};
use super::super::monitors::attention;
use crate::actions::session::attention::{Entry, Kind, Open};
use crate::actions::{session, worktree};

/// 匯入一個 repo，它有一個放在別處的 worktree
fn shop(stage: &Stage) -> (PathBuf, PathBuf) {
    let repository = stage.repository("shop");
    let other = stage.folder("trees").join("cart");
    git(&repository, &["worktree", "add", "-q", "-b", "cart", &other.to_string_lossy()]);
    let context = stage.gui.context.borrow().clone();
    fs::create_dir_all(context.local.state()).unwrap();
    worktree::add_root(&context, &repository).unwrap();
    stage.gui.snapshot.replace(Arc::new(worktree::snapshot(&context).unwrap()));
    (repository, other)
}

/// 重讀一次，等頁面換成新的
fn reread(stage: &Stage, done: impl Fn(&Overview<'_>) -> bool) {
    stage.gui.refresh();
    stage.wait("the page", |stage| {
        stage.gui.show_frame();
        done(&stage.window.global::<Overview<'_>>())
    });
}

#[test]
fn a_repository_page_lists_its_worktrees_whatever_the_sidebar_shows() {
    let stage = Stage::new();
    let (repository, other) = shop(&stage);
    let key = format!("dir:{}", repository.display());
    stage.gui.select_now(&key);
    reread(&stage, |page| page.get_key() == key.as_str() && page.get_worktrees().row_count() == 1);
    let page = stage.window.global::<Overview<'_>>();
    assert_eq!(page.get_worktrees().row_data(0).unwrap().title, "cart");
    assert_eq!(stage.window.get_place().branch, page_branch(&stage));
    // 沒有任何 session：給一顆開啟的按鈕
    assert!(labelled(&stage.window, "Open session").iter().any(|one| one.size().width > 0.0));

    // 側欄收合、搜尋都不影響
    stage.gui.collapsed.borrow_mut().insert(key);
    stage.window.set_filter("nothing matches this".into());
    let context = stage.gui.context.borrow().clone();
    let created = session::create(&context, &other, "cart work", "").unwrap();
    // 閒置的 session 不列，但頁面知道有 session
    reread(&stage, |shown| shown.get_has_sessions() && shown.get_worktrees().row_count() == 1);
    assert_eq!((page.get_worktrees().row_count(), page.get_sessions().row_count()), (1, 0), "{}", created.id);

    press(&stage.window, "Worktrees");
    assert!(labelled(&stage.window, "cart").is_empty(), "a folded section hides its rows");
}

#[test]
fn past_sessions_beyond_the_first_twenty_are_behind_show_more() {
    let stage = Stage::new();
    let (repository, _) = shop(&stage);
    let key = format!("dir:{}", repository.display());
    stage.gui.select_now(&key);
    reread(&stage, |page| page.get_key() == key.as_str());
    let rows: Vec<PastRow> = (1..=25)
        .map(|number| PastRow {
            id: number.to_string().into(),
            title: format!("talk {number}").into(),
            ..PastRow::default()
        })
        .collect();
    stage.window.global::<Inspector<'_>>().set_past(Rc::new(VecModel::from(rows)).into());
    // 捲出畫面的元件找不到，視窗拉高到全部放得下
    stage.window.window().set_size(slint::LogicalSize::new(1200.0, 2400.0));
    let shown = |title: &str| !labelled(&stage.window, title).is_empty();
    assert!(shown("talk 20") && !shown("talk 21"));

    press(&stage.window, "Show more");
    assert!(shown("talk 25"));
    assert!(!shown("Show more"));
}

#[test]
fn the_upstream_of_one_repository_is_not_shown_on_another() {
    let stage = Stage::new();
    let (repository, other) = shop(&stage);
    let remote = stage.folder("remote");
    git(&remote, &["init", "-q", "--bare"]);
    git(&repository, &["remote", "add", "origin", &remote.to_string_lossy()]);
    git(&repository, &["push", "-q", "-u", "origin", "HEAD"]);
    git(&repository, &["commit", "-q", "--allow-empty", "-m", "ahead"]);
    let shown = |text: &str| ElementHandle::find_by_accessible_label(&stage.window, text).count() > 0;

    stage.gui.select_now(&format!("dir:{}", repository.display()));
    stage.wait("the upstream", |stage| {
        stage.gui.show_frame();
        stage.window.global::<Overview<'_>>().get_upstream() == "↑1"
    });
    assert!(shown("↑1"));

    // 換過去的當下就不顯示，不等背景讀完
    let key = format!("dir:{}", other.display());
    stage.gui.select_now(&key);
    reread(&stage, |page| page.get_key() == key.as_str());
    assert!(!shown("↑1"));
}

/// repo 主要那一份現在的分支
fn page_branch(stage: &Stage) -> slint::SharedString {
    let snapshot = stage.gui.snapshot.borrow();
    let (repository, all) = snapshot.worktrees.iter().next().unwrap();
    all.iter().find(|one| &one.path == repository).unwrap().branch.as_str().into()
}

fn entry(kind: Kind, title: &str, directory: PathBuf) -> Entry {
    Entry {
        event: title.to_owned(),
        kind,
        id: title.to_owned(),
        title: title.to_owned(),
        directory,
        at: None,
        seen: false,
        quiet: true,
        open: Open::Todo,
    }
}

#[test]
fn folded_groups_stay_folded_after_leaving_the_waiting_page() {
    let stage = Stage::new();
    let folder = stage.folder("notes");
    let all = vec![entry(Kind::Todo, "call the bank", folder.clone()), entry(Kind::Approval, "push", folder)];
    attention::show_page(&stage.gui);
    attention::update(&stage.gui, &stage.window, all.clone());
    let shown = stage.window.global::<Waiting<'_>>();
    let ids = || shown.get_rows().iter().map(|one| one.id.to_string()).collect::<Vec<_>>();
    assert_eq!(ids(), ["approval", "push", "todo", "call the bank"]);

    shown.invoke_fold("approval".into());
    stage.window.set_page(0);
    attention::show_page(&stage.gui);
    assert_eq!(ids(), ["approval", "todo", "call the bank"]);

    shown.invoke_filter("todo".into());
    assert_eq!(ids(), ["todo", "call the bank"]);
    // 只看的那一種處理完了，回到全部
    attention::update(&stage.gui, &stage.window, all[1..].to_vec());
    assert_eq!(ids(), ["approval"]);
}
