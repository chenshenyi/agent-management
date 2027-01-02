//! 分頁 plugin 的回答變成畫面上的清單：列、篩選、按鈕、開關。清單原地更新（整份換掉捲動位置會跳回開頭）。

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::path::Path;

use slint::{Image, Model as _, ModelRc};

use super::super::main::view::{list, sync};
use super::super::ui::{
    ExternalAction, ExternalColumn, ExternalField, ExternalGraph, ExternalGraphLine, ExternalRow, ExternalSegment,
    FilterGroup, FilterOption, InputOption, MenuChoice, Pane,
};
use super::guides::{FOLDER, guides};
use am_plugin::{GraphHalf, Kind, Response};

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
        && old.folder == new.folder
        && old.single == new.single
        && (old.guide_root, old.guide_depth, old.guides, old.last, old.branching)
            == (new.guide_root, new.guide_depth, new.guides, new.last, new.branching)
        && old.detail == new.detail
        && old.detail_tone == new.detail_tone
        && old.meter == new.meter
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
        && old.field_tall == new.field_tall
        && old.field_text == new.field_text
        && old.label == new.label
        && old.meta == new.meta
        && old.body == new.body
        && old.more == new.more
        && old.status == new.status
}

/// 換掉一份清單的內容：原地更新，捲動位置與焦點才留著
fn place<T: Clone + 'static>(shown: &mut ModelRc<T>, rows: Vec<T>, same: impl Fn(&T, &T) -> bool) {
    let current = shown.clone();
    sync(&current, rows, same, |new| *shown = new);
}

/// `section` 相同的一行標籤；收進選單的（`tucked`）掛在第一行，各分組的第一項帶標題
fn filter_groups(filters: Vec<am_plugin::Action>) -> Vec<FilterGroup> {
    let option = |one: &am_plugin::Action, heading: &str| FilterOption {
        key: one.id.as_str().into(),
        label: one.title.as_str().into(),
        heading: heading.into(),
        on: one.checked,
    };
    let (tucked, shown): (Vec<_>, Vec<_>) = filters.into_iter().partition(|one| one.tucked);
    let mut menu = Vec::new();
    for section in tucked.chunk_by(|left, right| left.section == right.section) {
        menu.extend(
            section.iter().enumerate().map(|(index, one)| option(one, if index == 0 { &one.section } else { "" })),
        );
    }
    let picked = i32::try_from(menu.iter().filter(|one| one.on).count()).unwrap_or_default();
    let mut groups: Vec<FilterGroup> = shown
        .chunk_by(|left, right| left.section == right.section)
        .map(|group| FilterGroup {
            options: list(group.iter().map(|one| option(one, "")).collect()),
            ..FilterGroup::default()
        })
        .collect();
    if let Some(first) = groups.first_mut() {
        first.menu = list(menu);
        first.picked = picked;
    }
    groups
}

/// 一個功能的回答裡的各種清單放上畫面
pub fn fill(pane: &mut Pane, found: &mut Response) {
    pane.placeholder = mem::take(&mut found.placeholder).into();
    pane.summary = mem::take(&mut found.summary).into();
    pane.summary_tone = mem::take(&mut found.summary_tone).into();
    pane.empty = found.lines.join("\n").into();
    let same = |old: &FilterGroup, new: &FilterGroup| {
        same_list(&old.options, &new.options) && same_list(&old.menu, &new.menu) && old.picked == new.picked
    };
    place(&mut pane.filters, filter_groups(mem::take(&mut found.filters)), same);
    let footer = mem::take(&mut found.footer).into_iter().map(|one| action(one, false));
    place(&mut pane.footer, footer.collect(), PartialEq::eq);
    // 第一個欄位是單行輸入框時，圖示按鈕放在它右邊；文字開關與其他情況排在上面一排
    let beside = found.fields.first().is_some_and(|field| !field.multiline);
    let (inline, toggles): (Vec<_>, Vec<_>) =
        mem::take(&mut found.toggles).into_iter().partition(|one| beside && !one.icon.is_empty());
    let toggles = toggles.into_iter().map(|one| action(one, false));
    place(&mut pane.toggles, toggles.collect(), PartialEq::eq);
    let inline = inline.into_iter().map(|one| action(one, false));
    place(&mut pane.inline, inline.collect(), PartialEq::eq);
    let corner = mem::take(&mut found.corner).into_iter().map(|one| action(one, false));
    place(&mut pane.corner, corner.collect(), PartialEq::eq);
    let more = mem::take(&mut found.more).into_iter().filter(|one| !one.disabled);
    let more = more.map(|one| MenuChoice { id: one.id.into(), title: one.title.into() });
    place(&mut pane.more, more.collect(), PartialEq::eq);
    let menu = mem::take(&mut found.menu).into_iter().map(|one| action(one, false));
    place(&mut pane.menu, menu.collect(), PartialEq::eq);
    let commands = mem::take(&mut found.commands).into_iter().map(|one| action(one, false));
    place(&mut pane.commands, commands.collect(), PartialEq::eq);
    let every = found.rows.iter().chain(&found.lower);
    let images: BTreeSet<String> = every.flat_map(|one| &one.images).cloned().collect();
    place(&mut pane.rows, rows_of(&pane.id, mem::take(&mut found.rows)), same_row);
    place(&mut pane.lower, rows_of(&pane.id, mem::take(&mut found.lower)), same_row);
    PICTURES
        .with_borrow_mut(|read| read.retain(|(of, thumbnail), _| pane.id != of.as_str() || images.contains(thumbnail)));
    if found.split > 0 {
        pane.split = i32::from(found.split.clamp(20, 80));
    }
}

/// 一個功能離開畫面了：它的圖不留著
pub fn forget(id: &str) {
    PICTURES.with_borrow_mut(|read| read.retain(|(of, _), _| of != id));
}

thread_local! {
    /// 畫面上每個功能（代號）的卡片的圖，定時重讀時不重新解碼
    static PICTURES: RefCell<BTreeMap<(String, String), Image>> = RefCell::default();
}

/// 卡片上的圖。給的是縮圖；沒有縮圖（做不出來）時畫原圖，都讀不到是空的，下次再讀
fn picture(of: &str, thumbnail: &str) -> Image {
    PICTURES.with_borrow_mut(|read| {
        let key = (of.to_owned(), thumbnail.to_owned());
        if let Some(found) = read.get(&key) {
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
            read.insert(key, found.clone());
        }
        found.unwrap_or_default()
    })
}

/// 回答裡的列變成畫面的列
fn rows_of(of: &str, rows: Vec<am_plugin::TabRow>) -> Vec<ExternalRow> {
    let guides = guides(&rows);
    rows.into_iter()
        .zip(guides)
        .map(|(one, guide)| (one.field.clone().unwrap_or_default(), one, guide))
        .map(|(field, one, guide)| ExternalRow {
            single: one.icon == FOLDER || one.icon.starts_with("file"),
            folder: one.folder.into(),
            guide_root: guide.root,
            guide_depth: guide.below,
            guides: guide.mask,
            last: guide.last,
            branching: guide.branching,
            field: field.id.into(),
            field_hint: field.placeholder.into(),
            field_tall: field.tall,
            field_text: field.value.into(),
            choices: list(one.choices.into_iter().map(|item| action(item, true)).collect()),
            id: one.id.into(),
            text: one.text.into(),
            detail: one.detail.into(),
            detail_tone: one.detail_tone.into(),
            meter: one.meter.map_or(-1, |part| i32::from(part.min(100))),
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
            images: list(one.images.iter().map(|one| picture(of, one)).collect()),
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
    let option = |choice: am_plugin::Choice| InputOption {
        id: choice.id.into(),
        text: choice.text.into(),
        detail: choice.detail.into(),
    };
    ExternalField {
        id: one.id.into(),
        kind: match one.kind {
            Kind::Text => "text",
            Kind::Search => "search",
            Kind::Number => "number",
            Kind::Date => "date",
            Kind::Choice => "choice",
            Kind::Choices => "choices",
        }
        .into(),
        label: one.label.into(),
        optional: one.optional,
        options: list(one.options.into_iter().map(option).collect()),
        min: one.min.unwrap_or_default(),
        max: one.max.unwrap_or(i32::MAX),
        placeholder: one.placeholder.into(),
        text: one.value.into(),
        multiline: one.multiline,
        tall: one.tall,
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
        old.id == new.id.as_str() && old.multiline == new.multiline && old.columns.row_count() == new.columns.len()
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
            && old.label == new.label
            && (old.min, old.max, old.optional) == (new.min, new.max, new.optional)
            && same_list(&old.options, &new.options)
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
pub fn fields(pane: &mut Pane, upper: Vec<am_plugin::Field>, below: Vec<am_plugin::Field>, fresh: bool) -> bool {
    if let Some(new) = merge(&pane.below, below, fresh) {
        pane.below = new;
    }
    let replaced = merge(&pane.fields, upper, fresh);
    let whole = replaced.is_some();
    if let Some(new) = replaced {
        pane.fields = new;
    }
    whole
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;

    use am_plugin::{Response, TabRow};
    use slint::Model as _;

    use super::{PICTURES, Pane, fill, forget, picture};
    use crate::gui::flow_tests::Stage;

    #[test]
    fn a_picture_that_comes_late_is_read_and_one_that_left_is_dropped() {
        let stage = Stage::new();
        let file = stage.folder("cards").join("a.svg");
        let name = file.to_str().unwrap();
        assert_eq!(picture("approval", name).size().width, 0);
        fs::write(&file, r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"/>"#).unwrap();
        assert_eq!(picture("approval", name).size().width, 4);
        let mut pane = Pane { id: "approval".into(), ..Pane::default() };
        let card = || TabRow { card: true, images: vec![name.to_owned()], ..TabRow::default() };
        let held = || PICTURES.with_borrow(BTreeMap::len);
        // 上半部的圖不會因為下半部沒用到而被丟掉，也不會因為疊在一起的別的功能沒用到
        fill(&mut pane, &mut Response { rows: vec![card()], lower: vec![TabRow::default()], ..Response::default() });
        fill(&mut Pane { id: "todo".into(), ..Pane::default() }, &mut Response::default());
        assert_eq!(held(), 1);
        fill(&mut pane, &mut Response::default());
        assert_eq!(held(), 0);
        fill(&mut pane, &mut Response { rows: vec![card()], ..Response::default() });
        forget("approval");
        assert_eq!(held(), 0);
    }

    /// 分頁上面那一行輸入框：說得出要打什麼，按 Enter 加進清單，換了資料夾還在
    #[test]
    fn the_line_on_top_of_the_to_do_tab_adds_one() {
        let stage = Stage::new();
        let folder = stage.repository("shop");
        stage.open(&folder, "todo");
        assert_eq!(stage.pane("todo").placeholder, "New to-do (Enter)");
        stage.page().invoke_external_submit("todo".into(), "buy milk".into());
        stage.settled();
        assert!(stage.pane("todo").rows.iter().any(|row| row.text == "buy milk"));
        stage.open(&stage.repository("other"), "todo");
        assert_eq!(stage.pane("todo").placeholder, "New to-do (Enter)");
    }
}
