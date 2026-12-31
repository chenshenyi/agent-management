//! 分支線圖：展開 commit 時，看著的那一列留在原地。

use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::WindowEvent;
use slint::{ComponentHandle as _, LogicalPosition, LogicalSize};

use super::tabs;
use crate::gui::addons::rows::fill;
use crate::gui::layout_tests::window;
use crate::gui::ui::{AppWindow, Inspector};
use am_plugin::{Graph, GraphHalf, GraphLabel, GraphLine, Response, TabRow};

/// 展開的 commit 有幾個檔案
const FILES: usize = 8;

/// 300 個 commit，每七個有一個帶標籤（比較高）；`open` 的底下列出檔案
fn show(window: &AppWindow, open: &[usize]) {
    let line = GraphLine { from: 0, to: 0, color: 0, half: GraphHalf::Through };
    let mut bottom = Vec::new();
    for index in 0..300 {
        let labels = if index % 7 == 0 { vec![GraphLabel { text: "x".to_owned(), style: "branch" }] } else { vec![] };
        let graph = Graph { columns: 1, lines: vec![line], node: Some((0, 0)), labels, ..Graph::default() };
        let commit = TabRow {
            id: format!("c:{index}"),
            text: format!("commit {index}"),
            expanded: Some(open.contains(&index)),
            graph: Some(graph),
            ..TabRow::default()
        };
        bottom.push(commit);
        let files = if open.contains(&index) { FILES } else { 0 };
        bottom.extend((0..files).map(|file| TabRow {
            id: format!("f:{index}:{file}"),
            text: format!("file {index} {file}"),
            graph: Some(Graph { columns: 1, lines: vec![line], ..Graph::default() }),
            ..TabRow::default()
        }));
    }
    let rows = vec![TabRow::note("top".to_owned())];
    let lower = vec![TabRow { expanded: Some(false), strong: true, ..TabRow::note("Branches".to_owned()) }];
    let mut found = Response { rows, lower, bottom, split: 20, lower_split: 15, ..Response::default() };
    fill(&window.global::<Inspector<'_>>(), &mut found);
    settle();
}

fn settle() {
    for _ in 0..5 {
        mock_elapsed_time(Duration::from_millis(50));
    }
}

fn top(window: &AppWindow, text: &str) -> Option<f32> {
    let all = ElementHandle::find_by_element_type_name(window, "GraphRow");
    all.filter(|one| one.accessible_label().as_deref() == Some(text)).map(|one| one.absolute_position().y).next()
}

#[test]
fn opening_a_commit_leaves_it_where_it_is() {
    let window = window();
    tabs::fill(&window, &tabs::FRONT, &[], "git");
    let inspector = window.global::<Inspector<'_>>();
    window.window().set_size(LogicalSize::new(1280.0, 900.0));
    inspector.set_right_open(true);
    inspector.set_root("/".into());
    inspector.set_right_width(480.0);
    show(&window, &[]);
    let first = ElementHandle::find_by_element_type_name(&window, "GraphRow").next().unwrap().absolute_position();
    let position = LogicalPosition::new(first.x + 20.0, first.y + 100.0);
    window.window().dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: -5000.0 });
    settle();
    let seen: Vec<usize> = (0..300).filter(|one| top(&window, &format!("commit {one}")).is_some()).collect();
    let (upper, chosen) = (seen[2], seen[seen.len().div_euclid(2)]);
    let place = |index: usize| top(&window, &format!("commit {index}")).unwrap();
    // 開著、收起來、上面另一個已經開著時再開，點的那一個都不動
    for (watched, open) in
        [(chosen, vec![chosen]), (chosen, vec![]), (upper, vec![upper]), (chosen, vec![upper, chosen])]
    {
        let before = place(watched);
        show(&window, &open);
        assert!((place(watched) - before).abs() < 0.5, "{watched} {open:?}: {before} -> {}", place(watched));
    }
}
