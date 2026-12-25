//! 線圖裡的一列要畫的東西（內建的 Git 分頁交給畫面）。

/// 線畫在列的哪一段
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphHalf {
    /// 從上緣到點
    Upper,
    /// 從點到下緣
    Lower,
    /// 整列直直穿過（commit 底下展開的檔案）
    Through,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphLine {
    /// 上端、下端在第幾條
    pub from: u32,
    pub to: u32,
    /// 第幾個顏色，畫面自己循環
    pub color: u32,
    pub half: GraphHalf,
}

/// commit 上面的一個標籤
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphLabel {
    pub text: String,
    /// `here`（正在看的 worktree）、`worktree`、`branch`、`remote`
    pub style: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Graph {
    /// 整張圖最寬幾條：每一列的字才會對齊
    pub columns: u32,
    /// commit 的點在第幾條、什麼顏色；沒有點的列（檔案、載入更多）是 `None`
    pub node: Option<(u32, u32)>,
    /// 合併的 commit：點畫成空心
    pub merge: bool,
    pub lines: Vec<GraphLine>,
    pub labels: Vec<GraphLabel>,
}
