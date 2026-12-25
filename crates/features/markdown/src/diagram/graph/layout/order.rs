//! 層內的順序與垂直於流向的位置。

use std::collections::HashMap;

use super::{ACROSS, Item, PADDING};

const SWEEPS: usize = 6;

fn mean(values: impl Iterator<Item = f32>) -> Option<f32> {
    let (mut sum, mut count) = (0.0, 0.0);
    for value in values {
        sum += value;
        count += 1.0;
    }
    (count > 0.0).then(|| sum / count)
}

fn neighbours(items: &[Item], item: &Item, downward: bool) -> Option<f32> {
    let list = if downward { &item.above } else { &item.below };
    mean(list.iter().filter_map(|&other| items.get(other)).map(|one| one.center))
}

/// 一層裡重新排順序：照鄰居的位置，但同一群組的要連在一起
fn reorder(items: &[Item], layer: &[usize], downward: bool) -> Vec<usize> {
    let wanted: Vec<(usize, f32, &Item)> = layer
        .iter()
        .filter_map(|&index| items.get(index).map(|item| (index, item)))
        .map(|(index, item)| (index, neighbours(items, item, downward).unwrap_or(item.center), item))
        .collect();
    let mut sums: HashMap<usize, (f32, f32)> = HashMap::new();
    for &(_, place, item) in &wanted {
        for &group in &item.groups {
            let sum = sums.entry(group).or_default();
            sum.0 += place;
            sum.1 += 1.0;
        }
    }
    let mut keyed: Vec<(Vec<(f32, usize)>, usize)> = wanted
        .iter()
        .map(|&(index, place, item)| {
            let mut key: Vec<(f32, usize)> =
                item.groups.iter().map(|&group| (sums.get(&group).map_or(place, |sum| sum.0 / sum.1), group)).collect();
            key.push((place, index));
            (key, index)
        })
        .collect();
    keyed.sort_by(|left, right| {
        left.0
            .iter()
            .zip(&right.0)
            .map(|(one, other)| one.0.total_cmp(&other.0).then(one.1.cmp(&other.1)))
            .find(|order| order.is_ne())
            .unwrap_or_else(|| left.0.len().cmp(&right.0.len()))
    });
    keyed.into_iter().map(|one| one.1).collect()
}

/// 相鄰兩個之間至少要多遠（中心到中心）
pub fn apart(left: &Item, right: &Item) -> f32 {
    let common = left.groups.iter().zip(&right.groups).take_while(|(one, other)| one == other).count();
    let borders = left.groups.len().saturating_add(right.groups.len()).saturating_sub(common.saturating_mul(2));
    let borders = f32::from(u16::try_from(borders).unwrap_or(u16::MAX));
    borders.mul_add(PADDING + 4.0, (left.breadth + right.breadth).mul_add(0.5, ACROSS))
}

/// 順序不變、不重疊的前提下，盡量靠近各自想要的位置
fn place(items: &mut [Item], layer: &[usize], wanted: &[f32]) {
    let gaps: Vec<f32> = layer
        .windows(2)
        .map(|pair| match (pair.first().and_then(|&one| items.get(one)), pair.get(1).and_then(|&one| items.get(one))) {
            (Some(left), Some(right)) => apart(left, right),
            _ => ACROSS,
        })
        .collect();
    let mut low = wanted.to_vec();
    let mut floor = f32::MIN;
    for (index, value) in low.iter_mut().enumerate() {
        *value = value.max(floor);
        floor = *value + gaps.get(index).copied().unwrap_or_default();
    }
    let mut high = wanted.to_vec();
    let mut ceiling = f32::MAX;
    for (index, value) in high.iter_mut().enumerate().rev() {
        *value = value.min(ceiling);
        ceiling = *value - index.checked_sub(1).and_then(|before| gaps.get(before)).copied().unwrap_or_default();
    }
    // 兩個極端各自都不重疊，平均也不重疊
    for ((&index, one), other) in layer.iter().zip(low).zip(high) {
        if let Some(item) = items.get_mut(index) {
            item.center = f32::midpoint(one, other);
        }
    }
}

/// 決定每一層的順序與垂直流向的位置
pub fn arrange(items: &mut [Item], layers: &mut [Vec<usize>]) {
    let pack = |all: &mut [Item], layer: &[usize]| {
        let mut wanted = Vec::with_capacity(layer.len());
        let mut at = 0.0;
        let mut previous: Option<usize> = None;
        for &index in layer {
            if let (Some(before), Some(item)) = (previous.and_then(|one| all.get(one)), all.get(index)) {
                at += apart(before, item);
            }
            wanted.push(at);
            previous = Some(index);
        }
        let middle = at / 2.0;
        let wanted: Vec<f32> = wanted.iter().map(|one| one - middle).collect();
        place(all, layer, &wanted);
    };
    for layer in layers.iter() {
        pack(items, layer);
    }
    for sweep in 0..SWEEPS {
        let downward = sweep % 2 == 0;
        let mut order: Vec<usize> = (0..layers.len()).collect();
        if !downward {
            order.reverse();
        }
        for level in order {
            if let Some(layer) = layers.get_mut(level) {
                *layer = reorder(items, layer, downward);
                pack(items, layer);
            }
        }
    }
    // 順序定了，再把位置往鄰居靠
    for sweep in 0..SWEEPS {
        let downward = sweep % 2 == 0;
        let mut order: Vec<usize> = (0..layers.len()).collect();
        if !downward {
            order.reverse();
        }
        for level in order {
            let Some(layer) = layers.get(level) else {
                continue;
            };
            let wanted: Vec<f32> = layer
                .iter()
                .filter_map(|&index| items.get(index))
                .map(|item| neighbours(items, item, downward).unwrap_or(item.center))
                .collect();
            place(items, layer, &wanted);
        }
    }
}
