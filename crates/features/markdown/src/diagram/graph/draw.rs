//! 排好版的圖畫成 SVG。

use super::super::svg::{self, Anchor, Canvas};
use super::layout::{self, Layout, PADDING};
use super::{Graph, Node, Shape, Stroke};

type Area = (f32, f32, f32, f32);

/// 左、上、右、下
#[derive(Debug, Clone, Copy)]
struct Bounds(Area);

impl Bounds {
    const EMPTY: Self = Self((f32::MAX, f32::MAX, f32::MIN, f32::MIN));

    const fn add(&mut self, (left, top, right, bottom): Area) {
        let (a, b, c, d) = self.0;
        self.0 = (a.min(left), b.min(top), c.max(right), d.max(bottom));
    }
}

const fn around((x, y, wide, high): Area) -> Area {
    (x - wide / 2.0, y - high / 2.0, x + wide / 2.0, y + high / 2.0)
}

/// 群組框：裡面的節點與子群組，加上留白與標題
fn frames(graph: &Graph, layout: &Layout) -> Vec<Bounds> {
    let mut frames = vec![Bounds::EMPTY; graph.groups.len()];
    for (node, &place) in graph.nodes.iter().zip(&layout.nodes) {
        if let Some(frame) = node.group.and_then(|group| frames.get_mut(group)) {
            frame.add(around(place));
        }
    }
    // 群組裡的線轉彎的地方也要框在裡面
    for (edge, points) in graph.edges.iter().zip(&layout.edges) {
        let chain = |node: usize| graph.chain(graph.nodes.get(node).and_then(|one| one.group));
        let common = chain(edge.from).into_iter().zip(chain(edge.to)).take_while(|(one, other)| one == other).last();
        if let Some(frame) = common.and_then(|(group, _)| frames.get_mut(group)) {
            for &(x, y) in points.iter().skip(1).take(points.len().saturating_sub(2)) {
                frame.add((x, y, x, y));
            }
        }
    }
    // 子群組一定排在外層後面，倒著做就是由內而外
    for (index, group) in graph.groups.iter().enumerate().rev() {
        let Some(&Bounds((left, top, right, bottom))) = frames.get(index) else {
            continue;
        };
        if left > right {
            continue;
        }
        let height = svg::size(&group.title).1;
        let spare = layout::spare(&group.title, right - left);
        let padded = (left - PADDING - spare, top - PADDING - height, right + PADDING + spare, bottom + PADDING);
        if let Some(frame) = frames.get_mut(index) {
            *frame = Bounds(padded);
        }
        if let Some(parent) = group.parent.and_then(|parent| frames.get_mut(parent)) {
            parent.add(padded);
        }
    }
    frames
}

/// 框有沒有圈到不屬於它的節點、同一層的兩個框有沒有疊在一起：有的話圖會讓人看錯
fn misleading(graph: &Graph, layout: &Layout, frames: &[Bounds]) -> bool {
    let overlap = |(a, b, c, d): Area, (e, f, g, h): Area| a < g && e < c && b < h && f < d;
    frames.iter().zip(&graph.groups).enumerate().any(|(index, (&Bounds(frame), group))| {
        let stranger = graph
            .nodes
            .iter()
            .zip(&layout.nodes)
            .any(|(node, &place)| !graph.chain(node.group).contains(&index) && overlap(frame, around(place)));
        stranger
            || frames
                .iter()
                .zip(&graph.groups)
                .skip(index.saturating_add(1))
                .any(|(&Bounds(other), sibling)| sibling.parent == group.parent && overlap(frame, other))
    })
}

fn shape(canvas: &mut Canvas, node: &Node, (x, y, wide, high): Area) {
    let (left, top, right, bottom) = around((x, y, wide, high));
    let rect = |radius: f32| {
        format!(r#"rect x="{left:.1}" y="{top:.1}" width="{wide:.1}" height="{high:.1}" rx="{radius:.1}""#)
    };
    match node.shape {
        Shape::Box => canvas.shape(&rect(3.0), 0.07),
        Shape::Round => canvas.shape(&rect(9.0), 0.07),
        Shape::Pill => canvas.shape(&rect(high / 2.0), 0.07),
        Shape::Circle => canvas.shape(&format!(r#"circle cx="{x:.1}" cy="{y:.1}" r="{:.1}""#, wide / 2.0), 0.07),
        Shape::Diamond => canvas.shape(
            &format!(r#"path d="M{x:.1} {top:.1}L{right:.1} {y:.1}L{x:.1} {bottom:.1}L{left:.1} {y:.1}Z""#),
            0.07,
        ),
        Shape::Hexagon => {
            let (inner, outer) = (left + 12.0, right - 12.0);
            let path = format!(
                r#"path d="M{left:.1} {y:.1}L{inner:.1} {top:.1}H{outer:.1}L{right:.1} {y:.1}L{outer:.1} {bottom:.1}H{inner:.1}Z""#
            );
            canvas.shape(&path, 0.07);
        }
        Shape::Database => {
            let (radius, upper, lower, half) = (7.0, top + 7.0, bottom - 7.0, wide / 2.0);
            let path = format!(
                r#"path d="M{left:.1} {upper:.1}A{half:.1} {radius} 0 0 1 {right:.1} {upper:.1}V{lower:.1}A{half:.1} {radius} 0 0 1 {left:.1} {lower:.1}Z""#
            );
            canvas.shape(&path, 0.07);
            canvas.shape(
                &format!(r#"path d="M{left:.1} {upper:.1}A{half:.1} {radius} 0 0 0 {right:.1} {upper:.1}""#),
                0.0,
            );
        }
        Shape::Start => canvas.shape(&format!(r#"circle cx="{x:.1}" cy="{y:.1}" r="7""#), 0.85),
        Shape::End => {
            canvas.shape(&format!(r#"circle cx="{x:.1}" cy="{y:.1}" r="8""#), 0.0);
            canvas.shape(&format!(r#"circle cx="{x:.1}" cy="{y:.1}" r="4""#), 0.85);
        }
    }
    let offset = if node.shape == Shape::Database { 5.0 } else { 0.0 };
    canvas.text(x, y + offset, &node.label, Anchor::Middle);
}

/// 從節點中心朝 `toward` 走，離開節點外框的那一點
fn border(shape: Shape, (x, y, wide, high): Area, toward: (f32, f32)) -> (f32, f32) {
    let (dx, dy) = (toward.0 - x, toward.1 - y);
    let (across, down) = (dx.abs() / (wide / 2.0), dy.abs() / (high / 2.0));
    let reach = match shape {
        Shape::Diamond => across + down,
        Shape::Circle | Shape::Start | Shape::End => across.hypot(down),
        Shape::Box | Shape::Round | Shape::Pill | Shape::Hexagon | Shape::Database => across.max(down),
    };
    if reach <= 0.0 {
        return (x, y);
    }
    (x + dx / reach, y + dy / reach)
}

/// 轉角處改成圓弧的折線
fn smooth(points: &[(f32, f32)]) -> String {
    let mut path = String::new();
    for (index, &(x, y)) in points.iter().enumerate() {
        let before = index.checked_sub(1).and_then(|one| points.get(one));
        let after = points.get(index.saturating_add(1));
        match (before, after) {
            (None, _) => path = format!("M{x:.1} {y:.1}"),
            (Some(&(px, py)), Some(&(nx, ny))) => {
                let toward = |ox: f32, oy: f32| {
                    let length = (ox - x).hypot(oy - y).max(0.001);
                    let share = (14.0 / length).min(0.5);
                    ((ox - x).mul_add(share, x), (oy - y).mul_add(share, y))
                };
                let (entry, exit) = (toward(px, py), toward(nx, ny));
                path = format!("{path}L{:.1} {:.1}Q{x:.1} {y:.1} {:.1} {:.1}", entry.0, entry.1, exit.0, exit.1);
            }
            (Some(_), None) => path = format!("{path}L{x:.1} {y:.1}"),
        }
    }
    path
}

/// 連線經過的點：兩端切到節點外框；兩個節點間有好幾條線時往兩旁分開
fn route(graph: &Graph, layout: &Layout, index: usize) -> Option<Vec<(f32, f32)>> {
    let edge = graph.edges.get(index)?;
    let mut points = layout.edges.get(index)?.clone();
    let pair = |one: &super::Edge| (one.from.min(one.to), one.from.max(one.to));
    let shared = graph.edges.iter().filter(|one| pair(one) == pair(edge)).count();
    if shared > 1 && points.len() == 2 {
        let order = graph.edges.iter().take(index).filter(|one| pair(one) == pair(edge)).count();
        let order = f32::from(u16::try_from(order).unwrap_or_default());
        let shared = f32::from(u16::try_from(shared).unwrap_or_default());
        // 固定用編號小到大的方向算法線，反向的兩條才會分到兩邊
        let (low, high) = (layout.nodes.get(pair(edge).0)?, layout.nodes.get(pair(edge).1)?);
        let (dx, dy) = (high.0 - low.0, high.1 - low.1);
        let length = dx.hypot(dy).max(0.001);
        // 錯開的距離要放得下線上的字：直的圖看寬、橫的圖看高
        let apart = graph.edges.iter().filter(|one| pair(one) == pair(edge)).map(|one| {
            let (across, down) = svg::size(&one.label);
            if graph.direction.sideways() { down } else { across }
        });
        let shift = (order - (shared - 1.0) / 2.0) * (apart.fold(34.0, f32::max) + 10.0);
        let (start, end) = (*points.first()?, *points.last()?);
        let middle = (
            (-dy / length).mul_add(shift, f32::midpoint(start.0, end.0)),
            (dx / length).mul_add(shift, f32::midpoint(start.1, end.1)),
        );
        points.insert(1, middle);
    }
    let second = *points.get(1)?;
    let before = *points.get(points.len().checked_sub(2)?)?;
    let start = border(graph.nodes.get(edge.from)?.shape, *layout.nodes.get(edge.from)?, second);
    let end = border(graph.nodes.get(edge.to)?.shape, *layout.nodes.get(edge.to)?, before);
    *points.first_mut()? = start;
    *points.last_mut()? = end;
    Some(points)
}

/// 折線長度一半的地方
fn halfway(points: &[(f32, f32)]) -> (f32, f32) {
    let span = |pair: &[(f32, f32)]| match pair {
        &[(a, b), (c, d)] => (c - a).hypot(d - b),
        _ => 0.0,
    };
    let mut left: f32 = points.windows(2).map(span).sum::<f32>() / 2.0;
    for pair in points.windows(2) {
        let length = span(pair);
        if let &[(a, b), (c, d)] = pair
            && left <= length
        {
            let share = left / length.max(0.001);
            return ((c - a).mul_add(share, a), (d - b).mul_add(share, b));
        }
        left -= length;
    }
    points.first().copied().unwrap_or_default()
}

/// 一條連線、它的箭頭與線上的字
fn connect(canvas: &mut Canvas, bounds: &mut Bounds, graph: &Graph, layout: &Layout, index: usize) {
    let Some(edge) = graph.edges.get(index) else { return };
    let style = match edge.stroke {
        Stroke::Solid => r#"stroke-width="1.2""#,
        Stroke::Dotted => r#"stroke-width="1.2" stroke-dasharray="3 3""#,
        Stroke::Thick => r#"stroke-width="2.6""#,
    };
    if edge.from == edge.to {
        let Some(&place) = layout.nodes.get(edge.from) else { return };
        let (y, right) = (place.1, around(place).2);
        let path = format!(
            "M{right:.1} {:.1}C{:.1} {:.1} {:.1} {:.1} {right:.1} {:.1}",
            y - 8.0,
            right + 34.0,
            y - 22.0,
            right + 34.0,
            y + 22.0,
            y + 8.0
        );
        canvas.line(&path, style);
        canvas.mark(edge.head, (right + 14.0, y + 14.0), (right, y + 8.0));
        let (wide, _) = svg::size(&edge.label);
        canvas.text(right + 30.0, y, &edge.label, Anchor::Start);
        bounds.add((right, y - 24.0, right + 32.0 + wide, y + 24.0));
        return;
    }
    let Some(points) = route(graph, layout, index) else { return };
    canvas.line(&smooth(&points), style);
    for &(x, y) in &points {
        bounds.add((x, y, x, y));
    }
    if let [.., before, end] = points.as_slice() {
        canvas.mark(edge.head, *before, *end);
    }
    if let [start, after, ..] = points.as_slice() {
        canvas.mark(edge.tail, *after, *start);
    }
    if !edge.label.is_empty() {
        let (x, y) = halfway(&points);
        let (wide, high) = svg::size(&edge.label);
        canvas.tag(x, y, &edge.label);
        bounds.add(around((x, y, wide + 6.0, high)));
    }
}

pub fn draw(graph: &Graph, layout: &Layout) -> Option<String> {
    let frames = frames(graph, layout);
    if misleading(graph, layout, &frames) {
        return None;
    }
    let mut canvas = Canvas::default();
    let mut bounds = Bounds::EMPTY;
    for (group, &Bounds(area)) in graph.groups.iter().zip(&frames) {
        let (left, top, right, bottom) = area;
        if left > right {
            continue;
        }
        let rect = format!(
            r#"rect x="{left:.1}" y="{top:.1}" width="{:.1}" height="{:.1}" rx="6" stroke-dasharray="4 3""#,
            right - left,
            bottom - top
        );
        canvas.shape(&rect, 0.03);
        let (_, height) = svg::size(&group.title);
        canvas.text(left + 8.0, height.mul_add(0.5, top + 4.0), &group.title, Anchor::Start);
        bounds.add(area);
    }
    for index in 0..graph.edges.len() {
        connect(&mut canvas, &mut bounds, graph, layout, index);
    }
    for (node, &place) in graph.nodes.iter().zip(&layout.nodes) {
        shape(&mut canvas, node, place);
        bounds.add(around(place));
    }
    let Bounds((left, top, right, bottom)) = bounds;
    Some(canvas.finish(left - 6.0, top - 6.0, right - left + 12.0, bottom - top + 12.0))
}
