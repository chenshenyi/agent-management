//! 把群組框推開：框與框、框與不屬於它的節點不能疊在一起。

use std::iter;

use super::super::super::svg;
use super::super::Graph;
use super::order::apart;
use super::{ACROSS, Item, PADDING, spare};

/// 同一層裡要一起移動的東西：一個子群組，或一個直接在這一層的節點
struct Block {
    group: Option<usize>,
    item: usize,
    low: f32,
    high: f32,
    first: usize,
    last: usize,
}

impl Block {
    fn holds(&self, index: usize, item: &Item) -> bool {
        self.group.map_or(index == self.item, |group| item.groups.contains(&group))
    }
}

fn blocks(graph: &Graph, items: &[Item], parent: Option<usize>) -> Vec<Block> {
    let children = graph.groups.iter().enumerate().filter(|(_, group)| group.parent == parent);
    let mut found: Vec<Block> = children
        .filter_map(|(index, group)| {
            let members = || items.iter().filter(|item| item.groups.contains(&index));
            let low = members().map(|item| item.breadth.mul_add(-0.5, item.center)).reduce(f32::min)?;
            let high = members().map(|item| item.breadth.mul_add(0.5, item.center)).reduce(f32::max)?;
            // 直的圖裡標題橫著放，比內容寬的部分框會往兩邊撐
            let wider = if graph.direction.sideways() { 0.0 } else { spare(&group.title, high - low) };
            let first = members().map(|item| item.rank).min()?;
            let last = members().map(|item| item.rank).max()?;
            Some(Block { group: Some(index), item: 0, low: low - wider, high: high + wider, first, last })
        })
        .collect();
    if !found.is_empty() {
        let direct = items.iter().enumerate().filter(|(_, item)| item.groups.last().copied() == parent);
        found.extend(direct.map(|(index, item)| Block {
            group: None,
            item: index,
            low: item.breadth.mul_add(-0.5, item.center),
            high: item.breadth.mul_add(0.5, item.center),
            first: item.rank,
            last: item.rank,
        }));
    }
    found
}

/// 占到同一段層數的，垂直於流向的範圍要錯開
pub fn separate(graph: &Graph, items: &mut [Item], layers: &mut [Vec<usize>]) {
    let between = PADDING.mul_add(2.0, svg::LINE + 10.0);
    let beside = PADDING + ACROSS / 2.0;
    // 外層在前，推開外層時裡面的跟著走
    let parents: Vec<Option<usize>> = iter::once(None).chain((0..graph.groups.len()).map(Some)).collect();
    for parent in parents {
        let mut boxes = blocks(graph, items, parent);
        boxes
            .sort_by(|left, right| f32::midpoint(left.low, left.high).total_cmp(&f32::midpoint(right.low, right.high)));
        let mut placed: Vec<(f32, bool, usize, usize)> = Vec::new();
        for one in boxes {
            let is_group = one.group.is_some();
            let floor = placed
                .iter()
                .filter(|other| other.2 <= one.last && one.first <= other.3 && (is_group || other.1))
                .map(|other| other.0 + if is_group && other.1 { between } else { beside })
                .fold(f32::MIN, f32::max);
            let delta = (floor - one.low).max(0.0);
            for (index, item) in items.iter_mut().enumerate() {
                if one.holds(index, item) {
                    item.center += delta;
                }
            }
            placed.push((one.high + delta, is_group, one.first, one.last));
        }
    }
    // 推過之後，同一層照新的位置排序再補回間距
    for layer in layers {
        let center = |index: usize| items.get(index).map_or(0.0, |item| item.center);
        layer.sort_by(|&left, &right| center(left).total_cmp(&center(right)));
        let mut previous: Option<usize> = None;
        for &index in layer.iter() {
            let floor = match (previous.and_then(|one| items.get(one)), items.get(index)) {
                (Some(before), Some(item)) => before.center + apart(before, item),
                _ => f32::MIN,
            };
            if let Some(item) = items.get_mut(index) {
                item.center = item.center.max(floor);
            }
            previous = Some(index);
        }
    }
}
