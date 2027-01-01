//! 畫面上目前分頁裡的每個功能（`Inspector.panes`）：找一個、改一個、照排法增減。都改在原本的清單上，
//! 整份換掉的話打到一半的字、焦點與捲動位置都會不見。

use slint::{Model as _, ModelRc, VecModel};

use super::super::rows;
use crate::gui::main::view::list;
use crate::gui::ui::{ExternalRow, Inspector, Pane};

/// 一個功能除了內容以外的樣子
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub id: String,
    pub title: String,
    pub open: bool,
    /// 佔多少高度，只看彼此的比例
    pub weight: f32,
    /// 它上面那條線能不能拖
    pub drags: bool,
}

pub fn ids(page: &Inspector<'_>) -> Vec<String> {
    page.get_panes().iter().map(|one| one.id.to_string()).collect()
}

/// 在分頁裡，或在中間欄（一個功能的頁）
pub fn get(page: &Inspector<'_>, id: &str) -> Option<Pane> {
    page.get_panes().iter().find(|one| one.id == id).or_else(|| centre(page, id))
}

/// 中間欄的頁是這個功能的。還沒開過頁時它是空的（代號也是），不算
fn centre(page: &Inspector<'_>, id: &str) -> Option<Pane> {
    Some(page.get_page()).filter(|one| one.id == id && !id.is_empty())
}

/// 中間欄換成這個功能的頁；已經是它就留著內容
pub fn open_page(page: &Inspector<'_>, id: &str) {
    if page.get_page().id != id {
        page.set_page(Pane { id: id.into(), ..fresh() });
    }
}

/// 改一個功能；不在畫面上就不做。沒有變的不寫回去
pub fn edit(page: &Inspector<'_>, id: &str, change: impl FnOnce(&mut Pane)) {
    if let Some(old) = centre(page, id) {
        let mut new = old.clone();
        change(&mut new);
        if new != old {
            page.set_page(new);
        }
        return;
    }
    let panes = page.get_panes();
    let found = panes.iter().enumerate().find(|(_, one)| one.id == id);
    if let Some((index, old)) = found {
        let mut new = old.clone();
        change(&mut new);
        if new != old {
            panes.set_row_data(index, new);
        }
    }
}

fn shaped(mut pane: Pane, shape: &Shape) -> Pane {
    pane.id = shape.id.as_str().into();
    pane.title = shape.title.as_str().into();
    pane.open = shape.open;
    pane.weight = shape.weight;
    pane.drags = shape.drags;
    pane
}

/// 目前分頁的每個功能現在的樣子
pub fn shapes(page: &Inspector<'_>) -> Vec<Shape> {
    let shape = |one: Pane| Shape {
        id: one.id.into(),
        title: one.title.into(),
        open: one.open,
        weight: one.weight,
        drags: one.drags,
    };
    page.get_panes().iter().map(shape).collect()
}

/// 畫面上換成這幾個，由上到下。留著的保留內容；回傳新出現的
pub fn arrange(page: &Inspector<'_>, shapes: &[Shape]) -> Vec<String> {
    for gone in ids(page) {
        if shapes.iter().all(|one| one.id != gone) {
            rows::forget(&gone);
        }
    }
    let panes = page.get_panes();
    let Some(model) = panes.as_any().downcast_ref::<VecModel<Pane>>() else {
        page.set_panes(list(shapes.iter().map(|one| shaped(fresh(), one)).collect()));
        return shapes.iter().map(|one| one.id.clone()).collect();
    };
    let mut added = Vec::new();
    for (index, shape) in shapes.iter().enumerate() {
        let here = model.row_data(index).filter(|one| one.id == shape.id.as_str());
        if let Some(old) = here {
            let new = shaped(old.clone(), shape);
            if new != old {
                model.set_row_data(index, new);
            }
            continue;
        }
        let elsewhere = model.iter().position(|one| one.id == shape.id.as_str());
        let moved = elsewhere.map(|from| model.remove(from));
        if moved.is_none() {
            added.push(shape.id.clone());
        }
        model.insert(index, shaped(moved.unwrap_or_else(fresh), shape));
    }
    while model.row_count() > shapes.len() {
        model.remove(model.row_count().saturating_sub(1));
    }
    added
}

fn fresh() -> Pane {
    Pane { split: 50, ..Pane::default() }
}

/// 內容清掉，只留標題與排法
pub fn clear(page: &Inspector<'_>, id: &str, saying: &str) {
    edit(page, id, |pane| {
        *pane = Pane {
            id: pane.id.clone(),
            title: pane.title.clone(),
            open: pane.open,
            weight: pane.weight,
            drags: pane.drags,
            empty: saying.into(),
            ..fresh()
        };
    });
}

/// 目前分頁每一個功能的每一列
pub fn every_row(page: &Inspector<'_>) -> impl Iterator<Item = ExternalRow> {
    let all: Vec<ModelRc<_>> = page.get_panes().iter().flat_map(|one| [one.rows, one.lower]).collect();
    all.into_iter().flat_map(|rows| rows.iter().collect::<Vec<_>>())
}
