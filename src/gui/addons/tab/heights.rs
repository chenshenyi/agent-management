//! 疊在一起的功能各佔多高：拖一條線時誰讓給誰。畫面照「下限加上比例」排，這裡算出拖完之後的比例。

/// 一個功能現在的高度與最少要多高
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub open: bool,
    pub height: f32,
    pub least: f32,
    pub weight: f32,
}

impl Part {
    /// 還能讓出多少；收合的不讓
    fn room(&self) -> f32 {
        if self.open { (self.height - self.least).max(0.0) } else { 0.0 }
    }
}

/// 第 `line` 個功能上面那條線能不能拖：上下兩邊都要有展開的
pub fn drags(open: &[bool], line: usize) -> bool {
    let (above, below) = open.split_at(line.min(open.len()));
    above.contains(&true) && below.contains(&true)
}

/// 從 `side`（由近到遠）拿走 `wanted`，最近的先讓，到下限了再拿下一個
fn take(heights: &mut [f32], parts: &[Part], side: impl Iterator<Item = usize>, mut wanted: f32) {
    for index in side {
        if let (Some(height), Some(part)) = (heights.get_mut(index), parts.get(index)) {
            let given = part.room().min(wanted);
            *height -= given;
            wanted -= given;
        }
    }
}

/// 第 `line` 個功能上面那條線從按下的地方移動 `by`（往下是正的）之後，每個功能的比例。
/// 每次都從按下時的樣子算起：拖過頭再拖回來時，線還在指標底下、被推擠的也回到原本的高度
pub fn pulled(parts: &[Part], line: usize, by: f32) -> Vec<f32> {
    let mut heights: Vec<f32> = parts.iter().map(|one| one.height).collect();
    let above = (0..line.min(parts.len())).rev();
    let below = line..parts.len();
    let room = |side: &mut dyn Iterator<Item = usize>| -> f32 {
        side.filter_map(|index| parts.get(index)).map(Part::room).sum()
    };
    let is_open = |index: &usize| parts.get(*index).is_some_and(|one| one.open);
    let moved = by.clamp(-room(&mut above.clone()), room(&mut below.clone()));
    let grows = if moved > 0.0 { above.clone().find(is_open) } else { below.clone().find(is_open) };
    if let Some(height) = grows.and_then(|index| heights.get_mut(index)) {
        *height += moved.abs();
        if moved > 0.0 {
            take(&mut heights, parts, below, moved);
        } else {
            take(&mut heights, parts, above, -moved);
        }
    }
    // 展開的幾個比例總和不變：收合著的下次展開時，佔的才跟原本一樣
    let spare: f32 =
        parts.iter().zip(&heights).filter(|(one, _)| one.open).map(|(one, height)| height - one.least).sum();
    let total: f32 = parts.iter().filter(|one| one.open).map(|one| one.weight).sum();
    let weights = parts.iter().zip(&heights).map(|(one, height)| {
        if one.open && spare > 0.0 { ((height - one.least) / spare * total).max(0.0) } else { one.weight }
    });
    weights.collect()
}

#[cfg(test)]
mod tests {
    use super::{Part, drags, pulled};

    fn parts(all: &[(bool, f32)]) -> Vec<Part> {
        // 每個至少 80；比例照多出來的高度，總和 100
        let spare: f32 = all.iter().filter(|(open, _)| *open).map(|(_, height)| height - 80.0).sum();
        let weight = |height: f32| (height - 80.0) / spare * 100.0;
        let made = all.iter().map(|&(open, height)| Part {
            open,
            height,
            least: if open { 80.0 } else { 28.0 },
            weight: if open { weight(height) } else { 33.0 },
        });
        made.collect()
    }

    /// 照比例排出來的高度
    fn heights(parts: &[Part], weights: &[f32]) -> Vec<i32> {
        let spare: f32 = parts.iter().filter(|one| one.open).map(|one| one.height - one.least).sum();
        let total: f32 = parts.iter().zip(weights).filter(|(one, _)| one.open).map(|(_, weight)| *weight).sum();
        let shown = parts.iter().zip(weights).map(|(one, weight)| {
            let height = if one.open { weight.mul_add(spare / total, one.least) } else { one.height };
            format!("{height:.0}").parse().unwrap()
        });
        shown.collect()
    }

    #[test]
    fn a_line_takes_from_the_nearest_first() {
        let open = [(true, 300.0), (true, 200.0), (true, 180.0)];
        let folded = [(true, 300.0), (false, 28.0), (true, 200.0)];
        for (now, line, by, expected) in [
            (&open, 1, 50.0, vec![350, 150, 180]),
            // 中間的到了下限才動到再下一個；兩個都到了就停
            (&open, 1, 170.0, vec![470, 80, 130]),
            (&open, 1, 900.0, vec![520, 80, 80]),
            (&open, 2, 60.0, vec![300, 260, 120]),
            (&open, 2, -170.0, vec![250, 80, 350]),
            (&open, 2, -900.0, vec![80, 80, 520]),
            (&open, 1, 0.0, vec![300, 200, 180]),
            // 收合的不讓也不長：它上下的兩條線都是隔著它互換
            (&folded, 1, 60.0, vec![360, 28, 140]),
            (&folded, 2, -60.0, vec![240, 28, 260]),
        ] {
            let parts = parts(now);
            let weights = pulled(&parts, line, by);
            assert_eq!(heights(&parts, &weights), expected, "line {line} by {by}");
            let total =
                |all: &[f32]| parts.iter().zip(all).filter(|(one, _)| one.open).map(|(_, weight)| weight).sum::<f32>();
            assert!((total(&weights) - 100.0).abs() < 0.01, "{weights:?}");
        }
        let folded = parts(&folded);
        assert!((pulled(&folded, 1, 60.0)[1] - 33.0).abs() < 0.01);
    }

    #[test]
    fn a_line_moves_only_between_two_open_ones() {
        for (open, expected) in [
            ([true, true, true], [false, true, true]),
            ([true, false, true], [false, true, true]),
            ([false, true, true], [false, false, true]),
            ([true, true, false], [false, true, false]),
            ([false, false, true], [false, false, false]),
        ] {
            assert_eq!([0, 1, 2].map(|line| drags(&open, line)), expected, "{open:?}");
        }
    }
}
