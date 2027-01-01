//! 疊在同一個分頁的功能：各佔多高、收合、拖分隔線，與把標題列拖到別的地方。開真的視窗與 git repo。

use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::WindowEvent;
use slint::{ComponentHandle as _, LogicalPosition, LogicalSize, Model as _};

use super::{change, give, tabs};
use crate::gui::addons::tab::{self, panes};
use crate::gui::flow_tests::Stage;
use crate::gui::layout_tests::find::{center, click, hold, items, named, pick, press, release, right_click};
use crate::gui::layout_tests::window;
use crate::gui::ui::Inspector;
use crate::model::panel::{PaneSpot, TabRow};
use am_plugin::{Response, TabRow as Line};

fn settle() {
    for _ in 0..5 {
        mock_elapsed_time(Duration::from_millis(50));
    }
}

fn close(left: f32, right: f32) -> bool {
    (left - right).abs() < 1.5
}

/// 右側欄開著，選到一個 repo 的 Git 分頁
fn opened() -> Stage {
    let stage = Stage::new();
    stage.window.window().set_size(LogicalSize::new(1400.0, 1000.0));
    let page = stage.page();
    page.set_right_open(true);
    page.set_right_width(420.0);
    let folder = stage.repository("shop");
    stage.open(&folder, "git");
    settle();
    stage
}

/// 看得到標題的每個功能：代號、上緣、高度
fn sections(stage: &Stage) -> Vec<(String, f32, f32)> {
    let shapes = panes::shapes(&stage.page());
    let found = ElementHandle::find_by_element_type_name(&stage.window, "Section");
    let place = |one: ElementHandle| -> Option<(String, f32, f32)> {
        let titles = one.query_descendants().match_inherits("PaneTitle").find_all();
        let texts = titles.iter().flat_map(|title| title.query_descendants().match_inherits("TouchArea").find_all());
        let names: Vec<String> =
            texts.filter_map(|text| text.accessible_label()).map(|text| text.to_string()).collect();
        let shape = shapes.iter().find(|shape| names.contains(&shape.title))?;
        Some((shape.id.clone(), one.absolute_position().y, one.size().height))
    };
    found.filter_map(place).collect()
}

fn heights(stage: &Stage) -> Vec<f32> {
    sections(stage).into_iter().map(|(_, _, height)| height).collect()
}

fn height(stage: &Stage, name: &str) -> f32 {
    sections(stage).into_iter().find(|one| one.0 == name).unwrap().2
}

/// 標題列上空著的地方（按鈕與名稱的中間）
fn title(stage: &Stage, name: &str) -> LogicalPosition {
    let one = named(&stage.window, "TouchArea", name).remove(0);
    center(&one)
}

/// 按住第幾條線，依序移到離按下處這麼遠的地方再放開
fn pull(stage: &Stage, line: usize, stops: &[f32], mut between: impl FnMut(f32)) {
    let found = ElementHandle::find_by_element_type_name(&stage.window, "Divider").nth(line).unwrap();
    let start = found.absolute_position();
    let at = |offset: f32| LogicalPosition::new(start.x + 30.0, start.y + 3.0 + offset);
    hold(&stage.window, at(0.0), at(0.0));
    for distance in stops {
        stage.window.window().dispatch_event(WindowEvent::PointerMoved { position: at(*distance) });
        settle();
        between(*distance);
    }
    release(&stage.window, at(stops.last().copied().unwrap_or_default()));
    settle();
}

fn groups(stage: &Stage) -> String {
    let all = tab::every(&stage.gui);
    assert!(all.len() > 10);
    panes::ids(&stage.page()).join(" ")
}

#[test]
fn the_git_tab_is_a_stack_of_features_that_fold() {
    let stage = opened();
    assert_eq!(groups(&stage), "git compare branches stashes history");
    let all = sections(&stage);
    // 收著的只有標題（上面有一條線），展開的分掉其他的
    for name in ["compare", "branches", "stashes"] {
        assert!(close(height(&stage, name), 34.0), "{all:?}");
    }
    assert!(height(&stage, "git") > height(&stage, "history") && height(&stage, "history") > 200.0, "{all:?}");
    // 從上排到下，沒有空隙也沒有超出
    let pane = ElementHandle::find_by_element_type_name(&stage.window, "PaneStack").next().unwrap();
    let total: f32 = heights(&stage).iter().sum();
    assert!(close(total, pane.size().height), "{total} / {}", pane.size().height);

    // 點標題展開：列出分支；再點收起來，記著
    press(&stage.window, "Branches");
    stage.settled();
    settle();
    assert!(height(&stage, "branches") > 80.0, "{:?}", sections(&stage));
    assert!(stage.pane("branches").rows.row_count() > 0);
    assert_eq!(stage.gui.panel.layout().open.get("branches"), Some(&true));
    press(&stage.window, "Branches");
    settle();
    assert_eq!(stage.gui.panel.layout().open.len(), 0, "back to the default");

    // 全部收起來：標題都在上面
    for name in ["Git", "History"] {
        click(&stage.window, title(&stage, name));
    }
    settle();
    assert!(heights(&stage).iter().all(|one| *one < 35.0), "{:?}", sections(&stage));
}

#[test]
fn a_line_between_features_follows_the_pointer_and_is_remembered() {
    let stage = opened();
    let before = heights(&stage);
    // 中間收著的三個跟著線移動，讓出來的是歷史；拖的時候重讀也不跳回去
    for line in [0, 3] {
        let now = heights(&stage);
        pull(&stage, line, &[7.0, 31.0, 60.0], |by| {
            tab::reread(&stage.gui);
            stage.settled();
            let moved = heights(&stage);
            assert!(close(moved[0], now[0] + by) && close(moved[4], now[4] - by), "{line} {by}: {now:?} {moved:?}");
            assert!(close(moved[1], now[1]) && close(moved[3], now[3]), "{moved:?}");
        });
    }
    let after = heights(&stage);
    assert!(close(after[0], before[0] + 120.0), "{before:?} {after:?}");
    let kept = stage.gui.panel.layout().weights;
    assert!(kept.contains_key("git") && kept.contains_key("history") && !kept.contains_key("branches"), "{kept:?}");
    // 拖過頭再拖回來：線還在指標底下
    pull(&stage, 0, &[2000.0, -2000.0, 0.0], |_| {});
    assert!(heights(&stage).iter().zip(&after).all(|(now, old)| close(*now, *old)), "{after:?} {:?}", heights(&stage));
    // 只剩一個展開的：沒有線能拖
    press(&stage.window, "History");
    settle();
    let single = heights(&stage);
    pull(&stage, 3, &[-80.0], |_| {});
    assert_eq!(heights(&stage), single);
}

/// 太矮放不下時整疊可以捲，每一個至少看得到幾列
#[test]
fn a_short_window_scrolls_instead_of_squeezing() {
    let stage = opened();
    for name in ["Branches", "Stashed changes", "Compare"] {
        press(&stage.window, name);
    }
    stage.settled();
    stage.window.window().set_size(LogicalSize::new(1400.0, 420.0));
    settle();
    let all = sections(&stage);
    assert!(all.len() < 5 && all.iter().all(|(_, _, height)| *height >= 86.0), "{all:?}");
    let pane = ElementHandle::find_by_element_type_name(&stage.window, "PaneStack").next().unwrap();
    let position = LogicalPosition::new(pane.absolute_position().x + 40.0, pane.absolute_position().y + 10.0);
    stage.window.window().dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: -4000.0 });
    settle();
    let (last, top, height) = sections(&stage).pop().unwrap();
    assert_eq!(last, "history");
    assert!(close(top + height, pane.absolute_position().y + pane.size().height), "{:?}", sections(&stage));
}

/// 單獨一格的疊進別的分頁、在裡面換位置、拖成自己的分頁，都是拖標題列
#[test]
fn a_title_can_be_dragged_anywhere() {
    let stage = opened();
    let tab = |name: &str| center(&named(&stage.window, "TabButton", name)[0]);
    let drag = |from: LogicalPosition, to: LogicalPosition| {
        hold(&stage.window, from, to);
        settle();
        let marked = ElementHandle::find_by_element_id(&stage.window, "Section::mark").count()
            + ElementHandle::find_by_element_id(&stage.window, "RowTab::mark").count()
            + ElementHandle::find_by_element_id(&stage.window, "RowTab::joined").count();
        release(&stage.window, to);
        stage.settled();
        settle();
        assert_eq!(
            ElementHandle::find_by_element_type_name(&stage.window, "Section").count(),
            panes::ids(&stage.page()).len()
        );
        marked
    };
    // 單獨一格的待辦拖到 Git 的頁籤：疊在最下面，接著看那個分頁
    tab::select(&stage.gui, "todo");
    stage.settled();
    settle();
    assert_eq!(groups(&stage), "todo");
    assert_eq!(drag(title(&stage, "To-do"), title(&stage, "To-do")), 0);
    assert_eq!(drag(title(&stage, "To-do"), tab("Git")), 1);
    assert_eq!(groups(&stage), "git compare branches stashes history todo");
    // 再拖到歷史的上半：疊在歷史上面
    let (_, top, _) = sections(&stage).into_iter().find(|one| one.0 == "history").unwrap();
    let history = LogicalPosition::new(title(&stage, "History").x, top + 12.0);
    assert_eq!(drag(title(&stage, "To-do"), history), 1);
    assert_eq!(groups(&stage), "git compare branches stashes todo history");
    assert!(named(&stage.window, "TabButton", "To-do").is_empty());

    // 把它的標題拖到分頁列最前面：自己一個分頁，還是看著 Git
    let files = tab("Files");
    assert_eq!(drag(title(&stage, "To-do"), LogicalPosition::new(files.x - 30.0, files.y)), 1);
    assert_eq!(groups(&stage), "git compare branches stashes history");
    let row: Vec<String> = stage.page().get_tabs().iter().map(|one| one.id.to_string()).collect();
    assert_eq!(row[..2], ["todo", "files"]);

    // 歷史疊進檔案的分頁；放在自己身上不動
    assert_eq!(drag(title(&stage, "History"), tab("Files")), 1);
    assert_eq!(groups(&stage), "git compare branches stashes");
    assert_eq!(drag(title(&stage, "Branches"), title(&stage, "Branches")), 0);
    tab::select(&stage.gui, "history");
    stage.settled();
    settle();
    assert_eq!((groups(&stage).as_str(), stage.page().get_external_tab().as_str()), ("files history", "files"));

    // 第一個功能拿走：分頁改用下一個的名稱，重開還在
    assert_eq!(drag(title(&stage, "Files"), title(&stage, "History")), 0, "already above it");
    tab::rearrange(&stage.gui, TabRow::Stack { name: "files".to_owned(), spot: PaneSpot::Alone, whole: false });
    assert_eq!((groups(&stage).as_str(), stage.page().get_external_tab().as_str()), ("history", "history"));
    let kept = stage.gui.panel.layout().groups;
    assert!(kept.contains(&vec!["history".to_owned()]) && kept.contains(&vec!["files".to_owned()]), "{kept:?}");
    tab::rearrange(&stage.gui, TabRow::Reset);
    assert_eq!(groups(&stage), "git compare branches stashes history");
    assert_eq!(stage.gui.panel.layout().groups, Vec::<Vec<String>>::new());
}

/// 單獨一格的分頁也有標題列：點了收合，記著；預設收著的功能自己一個分頁時是展開的
#[test]
fn a_tab_with_one_feature_folds_too() {
    let stage = opened();
    tab::select(&stage.gui, "files");
    stage.settled();
    settle();
    let pane = ElementHandle::find_by_element_type_name(&stage.window, "PaneStack").next().unwrap();
    assert!(close(height(&stage, "files"), pane.size().height));
    click(&stage.window, title(&stage, "Files"));
    settle();
    assert!(close(height(&stage, "files"), 28.0), "{:?}", sections(&stage));
    assert_eq!(stage.gui.panel.layout().open.get("files"), Some(&false));
    // 點別的頁籤再回來還是收著；快捷鍵、選單與命令列指名要看它才展開
    for name in ["todo", "files"] {
        tab::select(&stage.gui, name);
        settle();
    }
    assert!(close(height(&stage, "files"), 28.0), "{:?}", sections(&stage));
    tab::choose(&stage.gui, "files");
    settle();
    assert!(close(height(&stage, "files"), pane.size().height));
    assert_eq!(stage.gui.panel.layout().open.len(), 0);

    tab::rearrange(&stage.gui, TabRow::Stack { name: "branches".to_owned(), spot: PaneSpot::Alone, whole: false });
    tab::select(&stage.gui, "branches");
    stage.settled();
    settle();
    assert_eq!(groups(&stage), "branches");
    assert!(height(&stage, "branches") > 200.0, "{:?}", sections(&stage));
    // 收合之後疊回去，還是收合的
    click(&stage.window, title(&stage, "Branches"));
    tab::rearrange(&stage.gui, TabRow::Reset);
    settle();
    assert!(close(height(&stage, "branches"), 34.0), "{:?}", sections(&stage));
}

/// 右鍵選單跟拖曳做得到一樣的事；指標離開視窗就取消
#[test]
fn the_menus_do_what_dragging_does() {
    let stage = opened();
    right_click(&stage.window, title(&stage, "Branches"));
    pick(&stage.window, "Move up");
    stage.settled();
    settle();
    assert_eq!(groups(&stage), "git branches compare stashes history");
    right_click(&stage.window, title(&stage, "Branches"));
    pick(&stage.window, "Move to its own tab");
    stage.settled();
    settle();
    assert_eq!(groups(&stage), "git compare stashes history");

    right_click(&stage.window, center(&named(&stage.window, "TabButton", "To-do")[0]));
    pick(&stage.window, "Combine with");
    pick(&stage.window, "Files");
    settle();
    assert!(named(&stage.window, "TabButton", "To-do").is_empty());
    right_click(&stage.window, center(&named(&stage.window, "TabButton", "Files")[0]));
    assert!(items(&stage.window, "Keep in the row").is_empty());
    pick(&stage.window, "Restore the default layout");
    stage.settled();
    settle();
    assert_eq!(groups(&stage), "git compare branches stashes history");

    let to = title(&stage, "History");
    hold(&stage.window, title(&stage, "Compare"), to);
    settle();
    stage.window.window().dispatch_event(WindowEvent::PointerExited);
    release(&stage.window, to);
    settle();
    assert_eq!(groups(&stage), "git compare branches stashes history");
}

/// 一個功能自己有兩串清單時（改動的檔案與內容）照舊：線停在兩成到八成
#[test]
fn a_feature_with_two_lists_splits_its_own_space() {
    let window = window();
    tabs::fill(&window, &tabs::FRONT, &[], "git");
    window.window().set_size(LogicalSize::new(1280.0, 900.0));
    let page = window.global::<Inspector<'_>>();
    page.set_right_open(true);
    page.set_root("/".into());
    page.set_right_width(480.0);
    let area = |name: &str, count: usize| -> Vec<Line> {
        (0..count)
            .map(|at| Line { id: format!("{name}{at}"), text: format!("{name} {at}"), ..Line::default() })
            .collect()
    };
    let show = |lower: usize| {
        give(&window, &mut Response { rows: area("a", 40), lower: area("b", lower), split: 40, ..Response::default() });
        settle();
    };
    let heights = || -> Vec<f32> {
        ElementHandle::find_by_element_type_name(&window, "RowList").map(|one| one.size().height).collect()
    };
    show(40);
    let [top, lower] = heights()[..] else { panic!("{:?}", heights()) };
    let free = top + lower;
    assert!(close(top, free * 0.4), "{top} {lower}");
    for (far, share, percent) in [(13.0, (top + 13.0) / free, None), (2000.0, 0.8, Some(80)), (-2000.0, 0.2, Some(20))]
    {
        let line = ElementHandle::find_by_element_type_name(&window, "Divider").next().unwrap();
        let start = center(&line);
        let end = LogicalPosition::new(start.x, start.y + far);
        hold(&window, start, end);
        settle();
        release(&window, end);
        settle();
        assert!((heights()[0] / free - share).abs() < 0.006, "{far}: {:?}", heights());
        let kept = change(&window, |pane| pane.split);
        assert!(percent.is_none_or(|expected| expected == kept), "{far}: {kept}");
    }
    show(0);
    assert_eq!(heights().len(), 1);
}
