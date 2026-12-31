//! Git 分頁三區（改動、分支、歷史）各佔高度的百分比：存起來的值換算成可以畫的、拖線與命令列的調整。

use crate::gui::addons::rows::PANE_LEAST;
use am_core::trf;

/// 沒調過時的改動區與分支區，剩下的是歷史
const CHANGES: u8 = 45;
const BRANCHES: u8 = 20;

/// 改動區與分支區的百分比；歷史區是剩下的。三區都不小於 [`PANE_LEAST`]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shares {
    pub(super) changes: u8,
    pub(super) branches: u8,
}

impl Shares {
    fn fitted(changes: u8, branches: u8) -> Self {
        let changes = changes.clamp(PANE_LEAST, 100 - 2 * PANE_LEAST);
        Self { changes, branches: branches.clamp(PANE_LEAST, 100 - PANE_LEAST - changes) }
    }

    /// 存起來的兩個數字，0 是沒存過。只有改動區的（分成三區之前的檔案，另一塊是分支加歷史）：
    /// 分支拿走五分之一，改動與歷史照原本的比分剩下的，分支收著時看起來跟原本一樣
    pub(super) fn of(changes: u8, branches: u8) -> Self {
        match (changes, branches) {
            (0, 0) => Self::fitted(CHANGES, BRANCHES),
            (changes, 0) => {
                let scaled = (u16::from(changes.min(100)) * u16::from(100 - BRANCHES)).div_euclid(100);
                Self::fitted(u8::try_from(scaled).unwrap_or(CHANGES), BRANCHES)
            }
            (0, branches) => Self::fitted(CHANGES, branches),
            (changes, branches) => Self::fitted(changes, branches),
        }
    }

    /// 調整分隔線的動作換成新的百分比，不是這類動作是 `None`。
    /// `split:<改動>,<分支>` 是拖完線；`split:<改動>` 與 `lower-split:<分支>` 只說一區（命令列），
    /// 差額跟下面那一區拿，下面那區到了下限才動到再下一區。分支區收合（`folded`）時跟拖線一樣，
    /// 改動區的差額跟歷史拿，看不見的分支區比例不變
    pub(super) fn moved(self, action: &str, folded: bool) -> Option<Result<Self, String>> {
        let number =
            |text: &str| text.parse::<u8>().map_err(|error| trf!("The percentage has to be a number: {error}", error));
        if let Some(values) = action.strip_prefix("split:") {
            return Some(match values.split_once(',') {
                Some((changes, branches)) => {
                    number(changes).and_then(|changes| Ok(Self::fitted(changes, number(branches)?)))
                }
                None if folded => number(values)
                    .map(|changes| Self::fitted(changes.min(100 - PANE_LEAST - self.branches), self.branches)),
                None => number(values).map(|changes| {
                    let changes = changes.clamp(PANE_LEAST, 100 - 2 * PANE_LEAST);
                    // 歷史不變
                    let both = self.changes + self.branches;
                    Self::fitted(changes, both.saturating_sub(changes))
                }),
            });
        }
        let values = action.strip_prefix("lower-split:")?;
        // 改動不變
        Some(number(values).map(|branches| Self::fitted(self.changes, branches)))
    }
}

#[cfg(test)]
mod tests {
    use super::{PANE_LEAST, Shares};

    fn shares(changes: u8, branches: u8) -> Shares {
        Shares { changes, branches }
    }

    #[test]
    fn saved_values_become_three_shares_within_the_limits() {
        for (saved, expected) in [
            ((0, 0), (45, 20)),
            // 舊檔只有改動區：改動與歷史的比不變
            ((55, 0), (44, 20)),
            ((20, 0), (16, 20)),
            ((80, 0), (64, 20)),
            ((255, 0), (70, 15)),
            ((1, 0), (15, 20)),
            ((0, 40), (45, 40)),
            ((40, 30), (40, 30)),
            ((90, 90), (70, 15)),
            ((15, 250), (15, 70)),
        ] {
            let found = Shares::of(saved.0, saved.1);
            assert_eq!(found, shares(expected.0, expected.1), "{saved:?}");
            assert!(100 - found.changes - found.branches >= PANE_LEAST, "{saved:?}");
        }
    }

    #[test]
    fn a_line_moves_only_the_two_areas_next_to_it() {
        let now = shares(40, 30);
        for (action, expected) in [
            ("split:50,20", (50, 20)),
            ("split:50", (50, 20)),
            ("split:30", (30, 40)),
            // 分支到了下限才動到歷史
            ("split:65", (65, 15)),
            ("split:99", (70, 15)),
            ("lower-split:40", (40, 40)),
            ("lower-split:0", (40, 15)),
            ("lower-split:99", (40, 45)),
        ] {
            assert_eq!(now.moved(action, false), Some(Ok(shares(expected.0, expected.1))), "{action}");
        }
        // 分支收合：只有改動與歷史互換
        for (action, expected) in
            [("split:30", (30, 30)), ("split:99", (55, 30)), ("split:50,20", (50, 20)), ("lower-split:40", (40, 40))]
        {
            assert_eq!(now.moved(action, true), Some(Ok(shares(expected.0, expected.1))), "{action}");
        }
        for action in ["split:x", "split:40,", "lower-split:-1"] {
            let problem = now.moved(action, false).unwrap().unwrap_err();
            assert!(problem.starts_with("The percentage has to be a number"), "{action}: {problem}");
        }
        assert_eq!(now.moved("tree", false), None);
    }
}
