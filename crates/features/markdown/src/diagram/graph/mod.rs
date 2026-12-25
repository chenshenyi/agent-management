//! 節點與連線的圖：流程圖與狀態圖讀成同一種資料，排版與畫法共用。

mod draw;
mod flowchart;
mod layout;
mod state;

use std::collections::HashMap;

use super::svg::Mark;

const MAX_NODES: usize = 150;
const MAX_EDGES: usize = 300;
const MAX_GROUPS: usize = 30;
const MAX_DEPTH: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Box,
    Round,
    Pill,
    Diamond,
    Circle,
    Hexagon,
    Database,
    /// 狀態圖的起點（實心點）
    Start,
    /// 狀態圖的終點
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stroke {
    Solid,
    Dotted,
    Thick,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Down,
    Up,
    Right,
    Left,
}

impl Direction {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "TD" | "TB" => Some(Self::Down),
            "BT" => Some(Self::Up),
            "LR" => Some(Self::Right),
            "RL" => Some(Self::Left),
            _ => None,
        }
    }

    pub const fn sideways(self) -> bool {
        matches!(self, Self::Right | Self::Left)
    }
}

#[derive(Debug)]
pub struct Node {
    pub label: Vec<String>,
    pub shape: Shape,
    pub group: Option<usize>,
}

#[derive(Debug)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub label: Vec<String>,
    pub stroke: Stroke,
    /// `to` 那一端的記號
    pub head: Mark,
    /// `from` 那一端的
    pub tail: Mark,
}

#[derive(Debug)]
pub struct Group {
    pub id: String,
    pub title: Vec<String>,
    pub parent: Option<usize>,
}

#[derive(Debug, Default)]
pub struct Graph {
    pub direction: Direction,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub groups: Vec<Group>,
    names: HashMap<String, usize>,
    /// 解析到的這一行在哪些群組裡
    open: Vec<usize>,
}

impl Graph {
    /// 同一個名稱是同一個節點；`drawn` 有值就改它的字與形狀
    pub fn node(&mut self, name: &str, drawn: Option<(Vec<String>, Shape)>) -> Option<usize> {
        let group = self.open.last().copied();
        let index = if let Some(&index) = self.names.get(name) {
            index
        } else {
            if self.nodes.len() >= MAX_NODES {
                return None;
            }
            self.nodes.push(Node { label: vec![name.to_owned()], shape: Shape::Box, group });
            let index = self.nodes.len().checked_sub(1)?;
            self.names.insert(name.to_owned(), index);
            index
        };
        let node = self.nodes.get_mut(index)?;
        // 先在外面提到、後來在群組裡寫的，歸群組
        node.group = node.group.or(group);
        if let Some((label, shape)) = drawn {
            node.label = label;
            node.shape = shape;
        }
        Some(index)
    }

    pub fn edge(&mut self, edge: Edge) -> Option<()> {
        (self.edges.len() < MAX_EDGES).then(|| self.edges.push(edge))
    }

    pub fn enter(&mut self, id: &str, title: &str) -> Option<()> {
        if self.groups.len() >= MAX_GROUPS || self.open.len() >= MAX_DEPTH {
            return None;
        }
        let parent = self.open.last().copied();
        self.groups.push(Group { id: id.to_owned(), title: super::svg::label(title), parent });
        self.open.push(self.groups.len().checked_sub(1)?);
        Some(())
    }

    pub fn leave(&mut self) -> Option<()> {
        self.open.pop().map(|_| ())
    }

    pub const fn depth(&self) -> usize {
        self.open.len()
    }

    /// `group` 與它外面的群組，最外層在前
    pub fn chain(&self, group: Option<usize>) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut current = group;
        while let Some(index) = current {
            chain.push(index);
            current = self.groups.get(index).and_then(|one| one.parent);
        }
        chain.reverse();
        chain
    }

    /// 畫出來。連到群組本身的線畫不了
    fn render(&self) -> Option<String> {
        let to_group = self.groups.iter().any(|group| self.names.contains_key(&group.id));
        if self.nodes.is_empty() || to_group || !self.open.is_empty() {
            return None;
        }
        draw::draw(self, &layout::layout(self)?)
    }
}

pub fn flowchart(head: &str, body: &[&str]) -> Option<String> {
    flowchart::parse(head, body)?.render()
}

pub fn state(body: &[&str]) -> Option<String> {
    state::parse(body)?.render()
}
