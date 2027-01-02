//! 狀態列上的那句話：只佔一行，放不下就省略，點開看全文，收掉之後額度回到原位。

use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::{ComponentHandle as _, LogicalSize, ModelRc, VecModel};

use crate::gui::addons;
use crate::gui::chrome::said::{self, Tone};
use crate::gui::flow_tests::Stage;
use crate::gui::layout_tests::find::{center, click, labelled, press};
use crate::gui::layout_tests::window;
use crate::gui::ui::{AppWindow, Editor, Extra, Features, LimitRow, Said, System, Usage};

const LONG: &str = "fatal: could not read from the remote repository\n\nPlease make sure you have the correct access rights and that the repository exists, then try the same thing once more";

fn line(window: &AppWindow) -> Option<ElementHandle> {
    ElementHandle::find_by_element_type_name(window, "SaidLine").next()
}

fn wait(seconds: usize) {
    for _ in 0..seconds {
        mock_elapsed_time(Duration::from_secs(1));
    }
}

/// 額度兩格、右邊一格 plugin，視窗縮到最小
fn crowded() -> AppWindow {
    let window = window();
    window.window().set_size(LogicalSize::new(860.0, 640.0));
    window.global::<Features<'_>>().set_usage(true);
    let limit = |name: &str| LimitRow { short_name: name.into(), reset_time: "2h 10m".into(), ..LimitRow::default() };
    window.global::<Usage<'_>>().set_limits(ModelRc::new(VecModel::from(vec![limit("5h"), limit("7d")])));
    let extra = Extra { id: "cpu".into(), text: "CPU 12%".into(), active: false };
    window.global::<System<'_>>().set_extras(ModelRc::new(VecModel::from(vec![extra])));
    window.global::<Said<'_>>().on_clear({
        let shown = window.as_weak();
        move || said::clear(&shown.unwrap())
    });
    window
}

#[test]
fn a_long_reason_takes_one_line_and_opens_in_full() {
    let window = crowded();
    assert!(line(&window).is_none());
    said::put(&window, "", Tone::Problem, LONG);
    let shown = line(&window).expect("the reason is not in the status bar");
    let bar = ElementHandle::find_by_element_type_name(&window, "StatusBar").next().unwrap();
    assert!(shown.size().width >= 96.0, "{:?}", shown.size());
    assert!(shown.size().height <= bar.size().height, "{:?}", shown.size());
    let extra = ElementHandle::find_by_element_type_name(&window, "Item").next().unwrap();
    assert!(shown.absolute_position().x + shown.size().width <= extra.absolute_position().x, "covers the extensions");
    assert!(extra.absolute_position().x + extra.size().width <= bar.size().width, "pushed out of the window");

    let text = ElementHandle::find_by_element_id(&window, "SaidLine::line").next().unwrap();
    assert!(!text.accessible_label().unwrap().contains('\n'), "more than one line");
    click(&window, center(&text));
    let whole = ElementHandle::find_by_element_id(&window, "StatusBar::whole").next().expect("nothing opened");
    assert_eq!(whole.accessible_label().unwrap(), LONG);
    let card = ElementHandle::find_by_element_type_name(&window, "PopupCard").next().unwrap();
    let bottom = |one: &ElementHandle| one.absolute_position().y + one.size().height;
    for button in labelled(&window, "Copy") {
        assert!(bottom(&button) <= bottom(&card), "the buttons hang out of the card");
        assert!(bottom(&whole) <= button.absolute_position().y, "the text runs into the buttons");
    }
    assert!(!labelled(&window, "Copy").is_empty());
    wait(12);
    assert_eq!(said::text(&window), LONG, "a reason stays until it is dismissed");
}

#[test]
fn a_result_goes_away_by_itself_and_the_rest_can_be_dismissed() {
    let window = crowded();
    said::put(&window, "", Tone::Done, "Saved");
    wait(6);
    said::put(&window, "", Tone::Done, "Saved again");
    wait(6);
    assert_eq!(said::text(&window), "Saved again", "each one is shown just as long");
    wait(4);
    assert_eq!(said::text(&window), "");
    assert!(line(&window).is_none());

    said::put(&window, "", Tone::Note, "Restart to use it");
    wait(12);
    assert_eq!(said::text(&window), "Restart to use it");
    press(&window, "Dismiss");
    assert!(line(&window).is_none());
}

/// 存不進去的原因只在檔案畫面開著時說
#[test]
fn why_a_file_was_not_saved_shows_only_with_the_file() {
    let window = crowded();
    window.global::<Editor<'_>>().set_problem("changed by someone else".into());
    assert!(line(&window).is_none());
    window.set_page(2);
    assert!(line(&window).is_some());
    press(&window, "Dismiss");
    assert_eq!(window.global::<Editor<'_>>().get_problem(), "");
    assert!(line(&window).is_none());
}

#[test]
fn why_an_action_failed_stays_until_the_next_action() {
    let stage = Stage::new();
    stage.open(&stage.repository("shop"), "git");
    let act = |name: &str| {
        addons::tab::refresh(&stage.gui, "git", None, Some(name.to_owned()));
        stage.settled();
    };
    // 沒有訊息、也沒有暫存任何東西
    act("commit");
    let said = || said::text(&stage.window);
    let reason = said();
    assert!(!reason.is_empty() && stage.pane("git").note.is_empty(), "it is said once, in the status bar");
    addons::tab::reread(&stage.gui);
    stage.settled();
    assert_eq!(said(), reason, "a timed reread is not an answer to the user");
    // 收掉之後重讀不會再跑出來，同一個動作再失敗一次會
    said::act(&stage.gui, false);
    addons::tab::reread(&stage.gui);
    stage.settled();
    assert_eq!(said(), "");
    act("commit");
    assert_eq!(said(), reason);
    act("tree");
    assert_eq!(said(), "");
}
