//! 所有分支的線圖：解析 `git log`、把每個 commit 排進一條直線（column），算出每一列要畫的線與標籤。

use std::collections::{BTreeMap, BTreeSet};

use am_core::trf;

/// 線圖裡的一個 commit
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub hash: String,
    pub short: String,
    pub author: String,
    /// 相對時間
    pub when: String,
    /// 第一個是主線
    pub parents: Vec<String>,
    /// 指到這裡的本機分支
    pub branches: Vec<String>,
    /// 指到這裡的 remote 分支（`origin/main`）
    pub remotes: Vec<String>,
    pub subject: String,
}

/// 解析 `--format=%H%x1f%h%x1f%an%x1f%ar%x1f%P%x1f%D%x1f%s%x1e`，搭配 `--decorate=full`
#[must_use]
pub fn parse(output: &str) -> Vec<Node> {
    output
        .split('\u{1e}')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').splitn(7, '\u{1f}');
            let hash = fields.next().filter(|hash| !hash.is_empty())?.to_owned();
            let (short, author, when) = (fields.next()?, fields.next()?, fields.next()?);
            let parents = fields.next()?.split_whitespace().map(str::to_owned).collect();
            let (mut branches, mut remotes) = (Vec::new(), Vec::new());
            for name in fields.next()?.split(", ") {
                let name = name.trim_start_matches("HEAD -> ");
                if let Some(local) = name.strip_prefix("refs/heads/") {
                    branches.push(local.to_owned());
                } else if let Some(remote) = name.strip_prefix("refs/remotes/") {
                    // `origin/HEAD` 只是指到另一個 remote 分支
                    if !remote.ends_with("/HEAD") {
                        remotes.push(remote.to_owned());
                    }
                }
            }
            Some(Node {
                hash,
                short: short.to_owned(),
                author: author.to_owned(),
                when: when.to_owned(),
                parents,
                branches,
                remotes,
                subject: fields.next()?.to_owned(),
            })
        })
        .collect()
}

/// 子節點排到父節點前面，其他照原本的順序。git 照時間列，時鐘不準的 commit 才會前後顛倒
#[must_use]
pub fn ordered(commits: Vec<Node>) -> Vec<Node> {
    let places: BTreeMap<String, usize> =
        commits.iter().enumerate().map(|(index, one)| (one.hash.clone(), index)).collect();
    // 每個 commit 還有幾個子節點沒排
    let mut children = vec![0_usize; commits.len()];
    let parents: Vec<Vec<usize>> = commits
        .iter()
        .map(|one| one.parents.iter().filter_map(|parent| places.get(parent).copied()).collect())
        .collect();
    for &parent in parents.iter().flatten() {
        if let Some(count) = children.get_mut(parent) {
            *count += 1;
        }
    }
    let mut ready: BTreeSet<usize> =
        children.iter().enumerate().filter(|(_, count)| **count == 0).map(|(index, _)| index).collect();
    let mut waiting: Vec<Option<Node>> = commits.into_iter().map(Some).collect();
    let mut sorted = Vec::with_capacity(waiting.len());
    while let Some(index) = ready.pop_first() {
        sorted.extend(waiting.get_mut(index).and_then(Option::take));
        for &parent in parents.get(index).into_iter().flatten() {
            if let Some(count) = children.get_mut(parent) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    ready.insert(parent);
                }
            }
        }
    }
    sorted
}

/// 一列裡的一段線畫在哪一半
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Half {
    /// 從列的上緣到 commit 的點
    Upper,
    /// 從點到下緣
    Lower,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    /// 上端在第幾條
    pub from: usize,
    /// 下端在第幾條
    pub to: usize,
    /// 第幾個顏色（一直往上加，畫的人自己循環）
    pub color: usize,
    pub half: Half,
}

/// 一個 commit 那一列
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// 點在第幾條
    pub column: usize,
    pub color: usize,
    pub edges: Vec<Edge>,
}

impl Row {
    /// 穿到下一列的線：（第幾條, 顏色）
    #[must_use]
    pub fn continuing(&self) -> Vec<(usize, usize)> {
        let below = self.edges.iter().filter(|one| one.half == Half::Lower);
        let mut found: Vec<(usize, usize)> = below.map(|one| (one.to, one.color)).collect();
        found.sort_unstable();
        found.dedup_by_key(|one| one.0);
        found
    }

    /// 這一列用到幾條
    #[must_use]
    pub fn width(&self) -> usize {
        let used = self.edges.iter().map(|one| one.from.max(one.to));
        used.chain([self.column]).max().map_or(0, |last| last.saturating_add(1))
    }
}

/// 一條線在等的父節點
#[derive(Clone, Copy)]
struct Lane<'commits> {
    wanted: &'commits str,
    color: usize,
}

type Lanes<'commits> = Vec<Option<Lane<'commits>>>;

fn free(lanes: &Lanes<'_>) -> usize {
    lanes.iter().position(Option::is_none).unwrap_or(lanes.len())
}

fn put<'commits>(lanes: &mut Lanes<'commits>, index: usize, lane: Lane<'commits>) {
    match lanes.get_mut(index) {
        Some(slot) => *slot = Some(lane),
        None => lanes.push(Some(lane)),
    }
}

/// 子節點要排在父節點前面。父節點在上限之外的，線一直往下
#[must_use]
pub fn layout(commits: &[Node]) -> Vec<Row> {
    let mut lanes = Lanes::new();
    let mut colors = 0;
    let mut fresh = || {
        colors += 1;
        colors - 1
    };
    commits
        .iter()
        .map(|commit| {
            let waiting = |lane: &Option<Lane<'_>>| lane.is_some_and(|lane| lane.wanted == commit.hash);
            let incoming = lanes.iter().position(&waiting);
            let column = incoming.unwrap_or_else(|| free(&lanes));
            let color =
                incoming.and_then(|_| lanes.get(column).copied().flatten()).map_or_else(&mut fresh, |l| l.color);
            let mut edges: Vec<Edge> = lanes
                .iter()
                .enumerate()
                .filter_map(|(index, lane)| {
                    let to = if waiting(lane) { column } else { index };
                    lane.map(|lane| Edge { from: index, to, color: lane.color, half: Half::Upper })
                })
                .collect();
            for lane in &mut lanes {
                if waiting(lane) {
                    *lane = None;
                }
            }
            edges.extend(lanes.iter().enumerate().filter_map(|(index, lane)| {
                lane.map(|lane| Edge { from: index, to: index, color: lane.color, half: Half::Lower })
            }));
            for (order, parent) in commit.parents.iter().enumerate() {
                let existing = lanes.iter().position(|lane| lane.is_some_and(|lane| lane.wanted == parent));
                // 主線留在自己這一條；合併進來的接到已經在等它的那一條
                let (to, lane) = match existing.filter(|_| order > 0) {
                    Some(index) => (index, lanes.get(index).copied().flatten().map_or(color, |lane| lane.color)),
                    None if order == 0 => (column, color),
                    None => (free(&lanes), fresh()),
                };
                if existing.is_none() || order == 0 {
                    put(&mut lanes, to, Lane { wanted: parent, color: lane });
                }
                edges.push(Edge { from: column, to, color: lane, half: Half::Lower });
            }
            while lanes.last().is_some_and(Option::is_none) {
                lanes.pop();
            }
            Row { column, color, edges }
        })
        .collect()
}

/// commit 旁邊的一個標籤
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// 分支名稱；detached 的 worktree 是空的
    pub branch: String,
    /// 停在這裡的 worktree 的資料夾名稱；只是分支時是空的
    pub folder: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 正在看的 worktree
    Here,
    /// 別的 worktree
    Worktree,
    Branch,
    Remote,
}

impl Label {
    #[must_use]
    pub fn text(&self) -> String {
        match (self.branch.as_str(), self.folder.as_str()) {
            (branch, "") => branch.to_owned(),
            ("", folder) => trf!("{folder} (detached)", folder),
            (branch, folder) if branch == folder => branch.to_owned(),
            (branch, folder) => format!("{branch} · {folder}"),
        }
    }
}

/// 一個 worktree 停在哪個 commit
#[derive(Debug, Clone, Copy)]
pub struct Head<'found> {
    pub folder: &'found str,
    pub hash: &'found str,
    pub branch: &'found str,
    /// 正在看的那一個
    pub here: bool,
}

/// 這個 commit 的標籤：正在看的 worktree、別的 worktree、沒有 worktree 的本機分支、remote 分支
#[must_use]
pub fn labels(commit: &Node, heads: &[Head<'_>]) -> Vec<Label> {
    let mut found: Vec<Label> = heads
        .iter()
        .filter(|one| one.hash == commit.hash)
        .map(|one| Label {
            branch: one.branch.to_owned(),
            folder: one.folder.to_owned(),
            kind: if one.here { Kind::Here } else { Kind::Worktree },
        })
        .collect();
    found.sort_by_key(|one| one.kind != Kind::Here);
    let plain = |branch: &String, kind| Label { branch: branch.clone(), folder: String::new(), kind };
    let checked_out: Vec<&str> = heads.iter().map(|one| one.branch).collect();
    let local = commit.branches.iter().filter(|name| !checked_out.contains(&name.as_str()));
    found.extend(local.map(|name| plain(name, Kind::Branch)));
    found.extend(commit.remotes.iter().map(|name| plain(name, Kind::Remote)));
    found
}

/// 從 `head` 往回走得到的 commit（只看清單裡有的）
#[must_use]
pub fn ancestors<'commits>(commits: &'commits [Node], head: &'commits str) -> BTreeSet<&'commits str> {
    let mut reached = BTreeSet::from([head]);
    for commit in commits {
        if reached.contains(commit.hash.as_str()) {
            reached.extend(commit.parents.iter().map(String::as_str));
        }
    }
    reached
}

#[cfg(test)]
mod tests {
    use super::{Half, Head, Kind, Node, Row, ancestors, labels, layout, ordered, parse};

    /// `commit:父節點…`，子節點在前
    fn commits(spec: &[&str]) -> Vec<Node> {
        spec.iter()
            .map(|one| {
                let (hash, parents) = one.split_once(':').unwrap();
                let record = format!("{hash}\u{1f}{hash}\u{1f}t\u{1f}now\u{1f}{parents}\u{1f}\u{1f}{hash}\u{1e}\n");
                parse(&record).remove(0)
            })
            .collect()
    }

    /// 每一列寫成「點在第幾條／上半的線｜下半的線」
    fn drawn(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| {
                let half = |wanted| {
                    let edges = row.edges.iter().filter(|one| one.half == wanted);
                    edges.map(|one| format!("{}{}", one.from, one.to)).collect::<Vec<_>>().join(" ")
                };
                format!("{}/{}|{}", row.column, half(Half::Upper), half(Half::Lower))
            })
            .collect()
    }

    #[test]
    fn lines_fork_and_merge() {
        for (history, expected) in [
            // 一直線
            (&["c:b", "b:a", "a:"][..], &["0/|00", "0/00|00", "0/00|"][..]),
            // 合併：第二個父節點另開一條，回到共同的祖先時併回來
            (&["m:a b", "b:o", "a:o", "o:"], &["0/|00 01", "1/00 11|00 11", "0/00 11|11 00", "0/00 10|"]),
            // 兩個分支頭
            (&["x:o", "y:o", "o:"], &["0/|00", "1/00|00 11", "0/00 10|"]),
            // octopus
            (&["m:a b c", "a:", "b:", "c:"], &["0/|00 01 02", "0/00 11 22|11 22", "1/11 22|22", "2/22|"]),
            // 合併進來的父節點已經有線在等
            (&["x:b", "m:a b", "b:", "a:"], &["0/|00", "1/00|00 11 10", "0/00 11|11", "1/11|"]),
        ] {
            assert_eq!(drawn(&layout(&commits(history))), expected, "{history:?}");
        }
    }

    #[test]
    fn children_come_before_parents_and_the_rest_stays_put() {
        for (listed, expected) in [
            (&["c:b", "x:", "b:a", "a:"][..], &["c", "x", "b", "a"][..]),
            // 時鐘不準：父節點先列出來
            (&["a:", "c:b", "x:a", "b:a gone"], &["c", "x", "b", "a"]),
        ] {
            let sorted = ordered(commits(listed));
            assert_eq!(sorted.iter().map(|one| one.hash.as_str()).collect::<Vec<_>>(), expected, "{listed:?}");
        }
    }

    #[test]
    fn a_finished_line_is_reused_and_missing_parents_go_on_down() {
        let rows = layout(&commits(&["a:", "b:gone", "c:"]));
        assert_eq!(drawn(&rows), ["0/|", "0/|00", "1/00|00"]);
        assert_eq!(rows[1].continuing(), [(0, rows[1].color)]);
        assert_eq!((rows[0].width(), rows[2].width()), (1, 2));
        assert_ne!(rows[0].color, rows[1].color);
    }

    #[test]
    fn refs_and_worktrees_become_labels() {
        let record = "h\u{1f}h\u{1f}t\u{1f}now\u{1f}p\u{1f}HEAD -> refs/heads/main, refs/heads/spare, \
                      refs/remotes/origin/main, refs/remotes/origin/HEAD\u{1f}s\u{1e}\n";
        let commit = parse(record).remove(0);
        assert_eq!((commit.branches.len(), commit.remotes.as_slice()), (2, &["origin/main".to_owned()][..]));
        let heads = [
            Head { folder: "other", hash: "h", branch: "", here: false },
            Head { folder: "repo", hash: "h", branch: "main", here: true },
        ];
        let found = labels(&commit, &heads);
        let shown: Vec<(String, Kind)> = found.iter().map(|one| (one.text(), one.kind)).collect();
        let expected = [
            ("main · repo", Kind::Here),
            ("other (detached)", Kind::Worktree),
            ("spare", Kind::Branch),
            ("origin/main", Kind::Remote),
        ];
        assert_eq!(shown, expected.map(|(text, kind)| (text.to_owned(), kind)));
    }

    #[test]
    fn only_what_the_head_reaches_counts() {
        let all = commits(&["x:o", "m:a b", "b:o", "a:o", "o:"]);
        assert_eq!(ancestors(&all, "m").into_iter().collect::<Vec<_>>(), ["a", "b", "m", "o"]);
    }
}
