//! 清單的排版：內容對齊第一個字、巢狀往內縮、項目之間比同一項裡的各塊遠。

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::{ComponentHandle as _, LogicalSize, ModelRc, VecModel};

use crate::gui::layout_tests::window;
use crate::gui::main::conversation::reply;
use crate::gui::ui::{Conversation, Detail, Features, Reply};

#[test]
fn numbers_align_their_text_and_nested_items_are_indented() {
    let window = window();
    window.window().set_size(LogicalSize::new(1200.0, 900.0));
    window.global::<Features<'_>>().set_markdown(true);
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    window.global::<Conversation<'_>>().set_answer("list".into());
    let blocks = reply::blocks("9. nine\n10. ten\n\n    more\n    - inner\n\nafter", &Arc::default());
    let shape: Vec<(String, bool)> = blocks.iter().map(|one| (one.marker.to_string(), one.column > 0.0)).collect();
    let expected = [("9.", true), ("10.", true), ("", true), ("◦", true), ("", false)];
    assert_eq!(shape, expected.map(|(marker, listed)| (marker.to_owned(), listed)));
    window.global::<Reply<'_>>().set_blocks(ModelRc::new(VecModel::from(blocks)));
    mock_elapsed_time(Duration::from_millis(20));
    let mut texts: Vec<(f32, f32, f32)> = ElementHandle::find_by_element_type_name(&window, "Rich")
        .map(|one| (one.absolute_position().y, one.absolute_position().x, one.size().height))
        .collect();
    texts.sort_by(|one, other| one.0.total_cmp(&other.0));
    let [nine, ten, more, inner, after] = texts.try_into().unwrap();
    assert!((nine.1 - ten.1).abs() < 0.5 && (ten.1 - more.1).abs() < 0.5, "{nine:?} {ten:?} {more:?}");
    assert!(inner.1 > ten.1 && after.1 < nine.1);
    let gap = |above: (f32, f32, f32), below: (f32, f32, f32)| (below.0 - above.0 - above.2).round();
    assert_eq!([gap(nine, ten), gap(ten, more), gap(more, inner), gap(inner, after)], [7.0, 4.0, 7.0, 10.0]);
}
