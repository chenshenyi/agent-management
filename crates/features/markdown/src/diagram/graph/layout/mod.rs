//! 分層排版：照連線方向分層，層內依鄰居位置排順序（同一群組的排在一起），再把每個節點往鄰居靠。

mod order;
mod rank;
mod separate;

use super::super::svg;
use super::{Graph, Shape};

const ACROSS: f32 = 28.0;
const ALONG: f32 = 42.0;
/// 群組框與裡面東西的距離
pub const PADDING: f32 = 14.0;
/// 節點加上長連線的占位最多這麼多個：排版在畫面的執行緒上做
const MAX_ITEMS: usize = 1500;

/// 節點，或長連線經過某一層時占的位置
#[derive(Debug, Default, Clone)]
struct Item {
    rank: usize,
    /// 垂直於流向的寬、沿流向的高
    breadth: f32,
    length: f32,
    center: f32,
    groups: Vec<usize>,
    above: Vec<usize>,
    below: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct Layout {
    /// 每個節點的中心與寬高，順序同 `Graph::nodes`
    pub nodes: Vec<(f32, f32, f32, f32)>,
    /// 每條連線經過的點（兩端是節點中心），順序同 `Graph::edges`
    pub edges: Vec<Vec<(f32, f32)>>,
}

fn node_size(graph: &Graph, index: usize) -> (f32, f32) {
    let Some(node) = graph.nodes.get(index) else {
        return (0.0, 0.0);
    };
    let (wide, high) = svg::size(&node.label);
    match node.shape {
        Shape::Start | Shape::End => (16.0, 16.0),
        Shape::Diamond if node.label.is_empty() => (28.0, 28.0),
        // 菱形要比字大很多，角落才不會壓到字
        Shape::Diamond => (wide.mul_add(1.35, 40.0), high.mul_add(1.6, 22.0)),
        Shape::Circle => {
            let across = wide.max(high) + 24.0;
            (across, across)
        }
        Shape::Database => (wide + 30.0, high + 30.0),
        Shape::Box | Shape::Round | Shape::Pill | Shape::Hexagon => ((wide + 28.0).max(44.0), high + 18.0),
    }
}

/// 沿流向排出每一層的位置，再依方向換成畫面座標
fn finish(graph: &Graph, items: &[Item], layers: &[Vec<usize>], paths: &[Vec<usize>]) -> Layout {
    let labelled = graph.edges.iter().any(|edge| !edge.label.is_empty());
    let extra = f32::from(u16::try_from(graph.groups.len().min(3)).unwrap_or_default()) * PADDING;
    // 橫向時線上的字沿著流向放，層距要裝得下
    let widest = graph.edges.iter().map(|edge| svg::size(&edge.label).0).fold(0.0, f32::max);
    let spacing = if graph.direction.sideways() && labelled {
        ALONG.max(widest + 34.0)
    } else if labelled {
        ALONG + svg::LINE
    } else {
        ALONG
    };
    let mut along = Vec::with_capacity(layers.len());
    let mut at = 0.0;
    for layer in layers {
        let thickest = layer.iter().filter_map(|&one| items.get(one)).map(|one| one.length).fold(0.0, f32::max);
        along.push(thickest.mul_add(0.5, at));
        at += thickest + spacing + extra;
    }
    let point = |index: usize| {
        let Some(item) = items.get(index) else {
            return (0.0, 0.0);
        };
        let main = along.get(item.rank).copied().unwrap_or_default();
        match graph.direction {
            super::Direction::Down => (item.center, main),
            super::Direction::Up => (item.center, -main),
            super::Direction::Right => (main, item.center),
            super::Direction::Left => (-main, item.center),
        }
    };
    let nodes = (0..graph.nodes.len())
        .map(|index| {
            let (x, y) = point(index);
            let (wide, high) = node_size(graph, index);
            (x, y, wide, high)
        })
        .collect();
    let edges = paths.iter().map(|path| path.iter().map(|&index| point(index)).collect()).collect();
    Layout { nodes, edges }
}

/// 標題比內容寬時，框往兩邊各多出多少
pub fn spare(title: &[String], content: f32) -> f32 {
    ((svg::size(title).0 + 16.0) - PADDING.mul_add(2.0, content)).max(0.0) / 2.0
}

/// 跨好幾層的連線，中間每一層放一個占位；回傳每條線經過的東西
fn thread(graph: &Graph, items: &mut Vec<Item>, rank: &[usize]) -> Vec<Vec<usize>> {
    let sideways = graph.direction.sideways();
    graph
        .edges
        .iter()
        .map(|edge| {
            let (start, end) = (rank.get(edge.from).copied().unwrap_or(0), rank.get(edge.to).copied().unwrap_or(0));
            let (top, bottom, up) = if start <= end { (edge.from, edge.to, false) } else { (edge.to, edge.from, true) };
            let mut path = vec![top];
            let common: Vec<usize> = items.get(top).map_or_default(|one| one.groups.clone());
            let other: Vec<usize> = items.get(bottom).map_or_default(|one| one.groups.clone());
            let groups: Vec<usize> =
                common.iter().zip(&other).take_while(|(one, two)| one == two).map(|(one, _)| *one).collect();
            // 中間那一格留給線上的字，幾條線並排時字才不會疊在一起
            let (wide, high) = svg::size(&edge.label);
            let room = if sideways { high } else { wide };
            for level in start.min(end).saturating_add(1)..start.max(end) {
                let breadth = if level == start.midpoint(end) { room.max(2.0) } else { 2.0 };
                items.push(Item { rank: level, breadth, groups: groups.clone(), ..Item::default() });
                path.push(items.len().saturating_sub(1));
            }
            path.push(bottom);
            for pair in path.windows(2) {
                if let &[above, below] = pair
                    && above != below
                {
                    if let Some(item) = items.get_mut(above) {
                        item.below.push(below);
                    }
                    if let Some(item) = items.get_mut(below) {
                        item.above.push(above);
                    }
                }
            }
            if up {
                path.reverse();
            }
            path
        })
        .collect()
}

/// 太大排不動的回 `None`
pub fn layout(graph: &Graph) -> Option<Layout> {
    let sideways = graph.direction.sideways();
    let back = rank::reversed(graph);
    let rank = rank::ranks(graph, &back);
    let mut items: Vec<Item> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let (wide, high) = node_size(graph, index);
            let (breadth, length) = if sideways { (high, wide) } else { (wide, high) };
            let rank = rank.get(index).copied().unwrap_or_default();
            Item { rank, breadth, length, groups: graph.chain(node.group), ..Item::default() }
        })
        .collect();
    let long = |edge: &super::Edge| {
        let at = |node: usize| rank.get(node).copied().unwrap_or(0);
        at(edge.from).abs_diff(at(edge.to)).saturating_sub(1)
    };
    if graph.edges.iter().map(long).fold(items.len(), usize::saturating_add) > MAX_ITEMS {
        return None;
    }
    let paths = thread(graph, &mut items, &rank);
    let levels = items.iter().map(|one| one.rank).max().map_or(0, |one| one.saturating_add(1));
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); levels];
    for (index, item) in items.iter().enumerate() {
        if let Some(layer) = layers.get_mut(item.rank) {
            layer.push(index);
        }
    }
    order::arrange(&mut items, &mut layers);
    separate::separate(graph, &mut items, &mut layers);
    Some(finish(graph, &items, &layers, &paths))
}
