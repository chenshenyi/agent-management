//! `stateDiagram` 的語法。

use super::super::svg::{self, Mark};
use super::{Direction, Edge, Graph, Shape, Stroke};

pub fn parse(body: &[&str]) -> Option<Graph> {
    let mut graph = Graph::default();
    for line in body {
        statement(&mut graph, &unclassed(line.trim_end_matches(';').trim()))?;
    }
    Some(graph)
}

/// 拿掉名稱後面的 `:::class`；第一個單獨的 `:` 之後是說明，不動
fn unclassed(line: &str) -> String {
    let mut text = line.to_owned();
    while let Some(at) = text.find(':')
        && text.get(at..).is_some_and(|rest| rest.starts_with(":::"))
    {
        let after = text.get(at.saturating_add(3)..).unwrap_or_default();
        let rest = after.trim_start_matches(|one: char| one.is_alphanumeric() || one == '_' || one == '-');
        text = format!("{}{rest}", text.get(..at).unwrap_or_default());
    }
    text
}

fn name(text: &str) -> Option<&str> {
    let text = text.trim();
    // 只有 `-` 的是並行區域的分隔線，不支援
    let plain = text.chars().any(|one| one.is_alphanumeric() || one == '_')
        && text.chars().all(|one| one.is_alphanumeric() || one == '_' || one == '-');
    plain.then_some(text)
}

/// `[*]` 在箭頭左邊是起點、右邊是終點，每一層群組各有自己的
fn end_point(graph: &mut Graph, text: &str, shape: Shape) -> Option<usize> {
    if text.trim() != "[*]" {
        return graph.node(name(text)?, None).inspect(|&index| {
            if let Some(node) = graph.nodes.get_mut(index)
                && node.shape == Shape::Box
            {
                node.shape = Shape::Round;
            }
        });
    }
    let scope = graph.open.last().copied();
    let key = format!("[*]{shape:?}{scope:?}");
    graph.node(&key, Some((Vec::new(), shape)))
}

fn statement(graph: &mut Graph, text: &str) -> Option<()> {
    if text == "}" {
        return graph.leave();
    }
    if let Some((from, rest)) = text.split_once("-->") {
        let (to, label) = rest.split_once(':').unwrap_or((rest, ""));
        let from = end_point(graph, from, Shape::Start)?;
        let to = end_point(graph, to, Shape::End)?;
        let label = if label.trim().is_empty() { Vec::new() } else { svg::label(label) };
        return graph.edge(Edge { from, to, label, stroke: Stroke::Solid, head: Mark::Arrow, tail: Mark::None });
    }
    let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    match word {
        "direction" => {
            // 群組裡的方向不支援
            if graph.depth() == 0 {
                graph.direction = Direction::parse(rest.trim())?;
            }
            Some(())
        }
        "classDef" | "class" | "style" | "hide" => Some(()),
        "state" => declare(graph, rest.trim()),
        _ => {
            if let Some((state, description)) = text.split_once(':') {
                return graph.node(name(state)?, Some((svg::label(description), Shape::Round))).map(|_| ());
            }
            graph.node(name(text)?, None).map(|_| ())
        }
    }
}

/// `state` 後面的：`"說明" as id`、`id {`、`id <<choice>>`
fn declare(graph: &mut Graph, rest: &str) -> Option<()> {
    if let Some(quoted) = rest.strip_prefix('"') {
        let (description, after) = quoted.split_once('"')?;
        let id = name(after.trim().strip_prefix("as ")?)?;
        return graph.node(id, Some((svg::label(description), Shape::Round))).map(|_| ());
    }
    if let Some(id) = rest.strip_suffix('{') {
        let id = name(id)?;
        return graph.enter(id, id);
    }
    if let Some(id) = rest.strip_suffix("<<choice>>") {
        return graph.node(name(id)?, Some((Vec::new(), Shape::Diamond))).map(|_| ());
    }
    graph.node(name(rest)?, Some((vec![rest.to_owned()], Shape::Round))).map(|_| ())
}
