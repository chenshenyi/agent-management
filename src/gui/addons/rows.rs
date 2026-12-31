//! 分頁 plugin 的回答變成畫面上的清單：列、篩選、按鈕、開關。清單原地更新（整份換掉捲動位置會跳回開頭）。

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::path::Path;

use slint::{Image, Model as _, ModelRc, SharedString};

use super::super::main::view::{list, sync};
use super::super::ui::{
    ExternalAction, ExternalColumn, ExternalField, ExternalGraph, ExternalGraphLine, ExternalRow, ExternalSegment,
    FilterGroup, FilterOption, Inspector, MenuChoice,
};
use am_plugin::{GraphHalf, Response};

/// 列的右鍵選單項目：有分組標題的是可以勾的（目前選中的有勾）
pub fn action(one: am_plugin::Action, grouped: bool) -> ExternalAction {
    let heading = if grouped { one.section } else { String::new() };
    ExternalAction {
        id: one.id.into(),
        title: one.title.into(),
        icon: one.icon.into(),
        disabled: one.disabled,
        checked: one.checked,
        switch: one.switch,
        heading: heading.into(),
    }
}

fn same_list<T: Clone + PartialEq + 'static>(old: &ModelRc<T>, new: &ModelRc<T>) -> bool {
    old.row_count() == new.row_count() && old.iter().zip(new.iter()).all(|(left, right)| left == right)
}

/// 一列有沒有變：選單是 `ModelRc`，直接比會看指標，所以逐項比
fn same_row(old: &ExternalRow, new: &ExternalRow) -> bool {
    old.id == new.id
        && old.text == new.text
        && old.detail == new.detail
        && old.detail_tone == new.detail_tone
        && old.depth == new.depth
        && old.check == new.check
        && old.icon == new.icon
        && old.spin == new.spin
        && old.tone == new.tone
        && old.expanded == new.expanded
        && old.leaf == new.leaf
        && old.selected == new.selected
        && old.strong == new.strong
        && old.drag == new.drag
        && old.refer == new.refer
        && same_graph(&old.graph, &new.graph)
        && same_card(old, new)
        && same_list(&old.menu, &new.menu)
        && same_list(&old.buttons, &new.buttons)
        && same_list(&old.segments, &new.segments)
}

fn same_graph(old: &ExternalGraph, new: &ExternalGraph) -> bool {
    old.columns == new.columns
        && old.node == new.node
        && old.color == new.color
        && old.merge == new.merge
        && same_list(&old.lines, &new.lines)
        && same_list(&old.labels, &new.labels)
}

/// 沒有線圖的列是預設值（`columns` 是 0）
fn graph_of(graph: Option<am_plugin::Graph>) -> ExternalGraph {
    let Some(graph) = graph else {
        return ExternalGraph { node: -1, ..ExternalGraph::default() };
    };
    let small = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
    let lines = graph.lines.iter().map(|one| ExternalGraphLine {
        from: small(one.from),
        to: small(one.to),
        color: small(one.color),
        half: match one.half {
            GraphHalf::Upper => 0,
            GraphHalf::Lower => 1,
            GraphHalf::Through => 2,
        },
    });
    let lines = list(lines.collect());
    let labels = graph.labels.into_iter().map(|one| ExternalSegment { text: one.text.into(), style: one.style.into() });
    ExternalGraph {
        columns: small(graph.columns),
        node: graph.node.map_or(-1, |(column, _)| small(column)),
        color: graph.node.map_or(0, |(_, color)| small(color)),
        merge: graph.merge,
        lines,
        labels: list(labels.collect()),
    }
}

fn same_card(old: &ExternalRow, new: &ExternalRow) -> bool {
    old.card == new.card
        && same_list(&old.images, &new.images)
        && same_list(&old.aside, &new.aside)
        && same_list(&old.choices, &new.choices)
        && old.field == new.field
        && old.field_hint == new.field_hint
        && old.field_text == new.field_text
        && old.label == new.label
        && old.meta == new.meta
        && old.body == new.body
        && old.more == new.more
        && old.status == new.status
}

/// 回答裡的各種清單放上畫面
pub fn fill(page: &Inspector<'_>, found: &mut Response) {
    let filters = mem::take(&mut found.filters);
    page.set_external_empty(found.lines.join("\n").into());
    let groups = filters.chunk_by(|left, right| left.section == right.section).map(|group| {
        let option = |one: &am_plugin::Action| FilterOption {
            key: one.id.as_str().into(),
            label: one.title.as_str().into(),
            heading: SharedString::new(),
            on: one.checked,
        };
        FilterGroup { options: list(group.iter().map(option).collect()) }
    });
    let same = |old: &FilterGroup, new: &FilterGroup| same_list(&old.options, &new.options);
    sync(&page.get_external_filters(), groups.collect(), same, |new| page.set_external_filters(new));
    let footer = mem::take(&mut found.footer).into_iter().map(|one| action(one, false));
    sync(&page.get_external_footer(), footer.collect(), PartialEq::eq, |new| page.set_external_footer(new));
    // 第一個欄位是單行輸入框時，圖示按鈕放在它右邊；文字開關與其他情況排在上面一排
    let beside = found.fields.first().is_some_and(|field| !field.multiline);
    let (inline, toggles): (Vec<_>, Vec<_>) =
        mem::take(&mut found.toggles).into_iter().partition(|one| beside && !one.icon.is_empty());
    let toggles = toggles.into_iter().map(|one| action(one, false));
    sync(&page.get_external_toggles(), toggles.collect(), PartialEq::eq, |new| page.set_external_toggles(new));
    let inline = inline.into_iter().map(|one| action(one, false));
    sync(&page.get_external_inline(), inline.collect(), PartialEq::eq, |new| page.set_external_inline(new));
    let corner = mem::take(&mut found.corner).into_iter().map(|one| action(one, false));
    sync(&page.get_external_corner(), corner.collect(), PartialEq::eq, |new| page.set_external_corner(new));
    let more = mem::take(&mut found.more).into_iter().filter(|one| !one.disabled);
    let more = more.map(|one| MenuChoice { id: one.id.into(), title: one.title.into() });
    sync(&page.get_external_more(), more.collect(), PartialEq::eq, |new| page.set_external_more(new));
    let menu = mem::take(&mut found.menu).into_iter().map(|one| action(one, false));
    sync(&page.get_external_menu(), menu.collect(), PartialEq::eq, |new| page.set_external_menu(new));
    let commands = mem::take(&mut found.commands).into_iter().map(|one| action(one, false));
    sync(&page.get_external_commands(), commands.collect(), PartialEq::eq, |new| page.set_external_commands(new));
    let every = found.rows.iter().chain(&found.lower).chain(&found.bottom);
    let shown: BTreeSet<String> = every.flat_map(|one| &one.images).cloned().collect();
    let three = !found.bottom.is_empty();
    page.set_external_rows_titles(titles(&found.rows));
    page.set_external_lower_titles(titles(&found.lower));
    page.set_external_bottom_titles(titles(&found.bottom));
    let upper = rows_of(mem::take(&mut found.rows));
    sync(&page.get_external_rows(), upper, same_row, |new| page.set_external_rows(new));
    let lower = rows_of(mem::take(&mut found.lower));
    sync(&page.get_external_lower(), lower, same_row, |new| page.set_external_lower(new));
    let bottom = rows_of(mem::take(&mut found.bottom));
    sync(&page.get_external_bottom(), bottom, same_row, |new| page.set_external_bottom(new));
    PICTURES.with_borrow_mut(|read| read.retain(|thumbnail, _| shown.contains(thumbnail)));
    if three {
        // 沒給（0）的照畫面上的，使用者拖過的才不會在下次重讀時跳回去
        let given = |value: u8, drawn: i32| if value > 0 { value } else { u8::try_from(drawn).unwrap_or_default() };
        let top = given(found.split, page.get_external_split()).clamp(PANE_LEAST, 100 - 2 * PANE_LEAST);
        let middle = given(found.lower_split, page.get_external_lower_split());
        let middle = middle.clamp(PANE_LEAST, 100 - PANE_LEAST - top);
        page.set_external_split(i32::from(top));
        page.set_external_lower_split(i32::from(middle));
    } else if found.split > 0 {
        page.set_external_split(i32::from(found.split.clamp(20, 80)));
    }
}

/// 三串列時每一串最少佔的百分比（跟 `external.slint` 拖線的下限一樣）
pub const PANE_LEAST: u8 = 15;

/// 整串只有收合著的區段標題時是幾個（畫面只給它標題的高度），不是就是 0
fn titles(rows: &[am_plugin::TabRow]) -> i32 {
    let title = |one: &am_plugin::TabRow| one.strong && one.depth == 0 && one.expanded == Some(false) && !one.card;
    if rows.iter().all(title) { i32::try_from(rows.len()).unwrap_or_default() } else { 0 }
}

thread_local! {
    /// 畫面上這些卡片的圖，定時重讀時不重新解碼
    static PICTURES: RefCell<BTreeMap<String, Image>> = RefCell::default();
}

/// 卡片上的圖。給的是縮圖；沒有縮圖（做不出來）時畫原圖，都讀不到是空的，下次再讀
fn picture(thumbnail: &str) -> Image {
    PICTURES.with_borrow_mut(|read| {
        if let Some(found) = read.get(thumbnail) {
            return found.clone();
        }
        let original = || {
            let stem = thumbnail.strip_suffix(".thumbnail.png")?;
            let exists = |extension| Path::new(&format!("{stem}.{extension}")).is_file();
            Some(format!("{stem}.{}", if exists("jpg") { "jpg" } else { "png" }))
        };
        let found = Image::load_from_path(Path::new(thumbnail))
            .ok()
            .or_else(|| Image::load_from_path(Path::new(&original()?)).ok());
        if let Some(found) = &found {
            read.insert(thumbnail.to_owned(), found.clone());
        }
        found.unwrap_or_default()
    })
}

/// 回答裡的列變成畫面的列
fn rows_of(rows: Vec<am_plugin::TabRow>) -> Vec<ExternalRow> {
    rows.into_iter()
        .map(|one| (one.field.clone().unwrap_or_default(), one))
        .map(|(field, one)| ExternalRow {
            field: field.id.into(),
            field_hint: field.placeholder.into(),
            field_text: field.value.into(),
            choices: list(one.choices.into_iter().map(|item| action(item, true)).collect()),
            id: one.id.into(),
            text: one.text.into(),
            detail: one.detail.into(),
            detail_tone: one.detail_tone.into(),
            depth: i32::try_from(one.depth.min(20)).unwrap_or_default(),
            check: one.checked.map_or(-1, i32::from),
            icon: one.icon.into(),
            spin: one.spin,
            tone: one.tone.into(),
            menu: list(one.menu.into_iter().map(|item| action(item, true)).collect()),
            segments: list(
                one.segments
                    .into_iter()
                    .map(|part| ExternalSegment { text: part.text.into(), style: part.style.into() })
                    .collect(),
            ),
            expanded: one.expanded.map_or(-1, i32::from),
            leaf: one.leaf,
            selected: one.selected,
            strong: one.strong,
            buttons: list(one.buttons.into_iter().map(|item| action(item, false)).collect()),
            drag: one.drag,
            graph: graph_of(one.graph),
            card: one.card,
            pick: one.pick,
            images: list(one.images.iter().map(|one| picture(one)).collect()),
            aside: list(one.aside.into_iter().map(|item| action(item, false)).collect()),
            label: one.label.into(),
            meta: one.meta.into(),
            body: one.body.into(),
            more: one.more.into(),
            status: one.status.into(),
            refer: one.refer.into(),
        })
        .collect()
}

fn field(one: am_plugin::Field) -> ExternalField {
    let buttons = |all: Vec<am_plugin::Action>| list(all.into_iter().map(|item| action(item, false)).collect());
    let column = |inside: am_plugin::Field| ExternalColumn {
        id: inside.id.into(),
        label: inside.placeholder.into(),
        text: inside.value.into(),
    };
    ExternalField {
        id: one.id.into(),
        placeholder: one.placeholder.into(),
        text: one.value.into(),
        multiline: one.multiline,
        tall: one.tall,
        narrow: one.narrow,
        inner: buttons(one.inner),
        buttons: buttons(one.buttons),
        check: one.checked.map_or(0, |checked| if checked { 2 } else { 1 }),
        note: one.note,
        columns: list(one.columns.into_iter().map(column).collect()),
    }
}

/// 一組欄位照回答更新。`fresh` 或欄位換了一組時回傳新的清單，放進 plugin 記的內容；
/// 之後輸入框的字以使用者打的為準，plugin 明說要換（`replace`）的才換掉，其他每次照回答更新
fn merge(
    current: &ModelRc<ExternalField>,
    fields: Vec<am_plugin::Field>,
    fresh: bool,
) -> Option<ModelRc<ExternalField>> {
    let same = |old: &ExternalField, new: &am_plugin::Field| {
        old.id == new.id.as_str() && old.columns.row_count() == new.columns.len()
    };
    let same_shape =
        current.row_count() == fields.len() && current.iter().zip(&fields).all(|(old, new)| same(&old, new));
    let rows = fields.into_iter().map(|one| {
        let replace = one.replace;
        (field(one), replace)
    });
    if fresh || !same_shape {
        return Some(list(rows.map(|(row, _)| row).collect()));
    }
    for (index, (mut new, replace)) in rows.enumerate() {
        let Some(old) = current.row_data(index) else {
            continue;
        };
        if !replace {
            new.text = old.text.clone();
            // 換掉清單會讓打到一半的小輸入框失去焦點
            new.columns = old.columns.clone();
        }
        let unchanged = old.placeholder == new.placeholder
            && old.text == new.text
            && old.check == new.check
            && same_list(&old.inner, &new.inner)
            && same_list(&old.buttons, &new.buttons);
        if !unchanged {
            current.set_row_data(index, new);
        }
    }
    None
}

/// 輸入框之外的欄位，與主要按鈕下面的那一組（見 [`merge`]）。上面那組整組換上時回傳 `true`
pub fn fields(page: &Inspector<'_>, upper: Vec<am_plugin::Field>, below: Vec<am_plugin::Field>, fresh: bool) -> bool {
    if let Some(new) = merge(&page.get_external_below(), below, fresh) {
        page.set_external_below(new);
    }
    let replaced = merge(&page.get_external_fields(), upper, fresh);
    let whole = replaced.is_some();
    if let Some(new) = replaced {
        page.set_external_fields(new);
    }
    whole
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;

    use am_plugin::{Response, TabRow};
    use slint::ComponentHandle as _;

    use super::{PICTURES, fill, picture};
    use crate::gui::flow_tests::Stage;
    use crate::gui::ui::Inspector;

    #[test]
    fn a_picture_that_comes_late_is_read_and_one_that_left_is_dropped() {
        let stage = Stage::new();
        let file = stage.folder("cards").join("a.svg");
        let name = file.to_str().unwrap();
        assert_eq!(picture(name).size().width, 0);
        fs::write(&file, r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"/>"#).unwrap();
        assert_eq!(picture(name).size().width, 4);
        let page = stage.window.global::<Inspector<'_>>();
        let card = || TabRow { card: true, images: vec![name.to_owned()], ..TabRow::default() };
        // 上半部的圖不會因為下半部沒用到而被丟掉
        fill(&page, &mut Response { rows: vec![card()], lower: vec![TabRow::default()], ..Response::default() });
        assert_eq!(PICTURES.with_borrow(BTreeMap::len), 1);
        fill(&page, &mut Response::default());
        assert_eq!(PICTURES.with_borrow(BTreeMap::len), 0);
    }
}
