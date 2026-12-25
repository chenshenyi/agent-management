//! `flowchart`／`graph` 的語法。

use super::super::svg::{self, Mark};
use super::{Direction, Edge, Graph, Shape, Stroke};

/// 節點形狀的開頭與結尾；長的開頭排前面
const SHAPES: [(&str, &str, Shape); 12] = [
    ("((", "))", Shape::Circle),
    ("([", "])", Shape::Pill),
    ("[(", ")]", Shape::Database),
    ("[[", "]]", Shape::Box),
    ("{{", "}}", Shape::Hexagon),
    ("[/", "/]", Shape::Box),
    ("[\\", "\\]", Shape::Box),
    ("[", "]", Shape::Box),
    ("(", ")", Shape::Round),
    ("{", "}", Shape::Diamond),
    (">", "]", Shape::Box),
    ("@{", "}", Shape::Box),
];

/// 只改顏色與行為、不影響結構的指令
const IGNORED: [&str; 7] = ["style", "classDef", "class", "click", "linkStyle", "accTitle:", "accDescr:"];

pub fn parse(head: &str, body: &[&str]) -> Option<Graph> {
    let mut graph = Graph::default();
    let mut words = head.trim_end_matches(';').split_whitespace().skip(1);
    if let Some(word) = words.next() {
        graph.direction = Direction::parse(word)?;
    }
    for line in body {
        statements(line).into_iter().try_for_each(|one| statement(&mut graph, one))?;
    }
    Some(graph)
}

/// 用 `;` 分開的幾句；引號裡的不算
fn statements(line: &str) -> Vec<&str> {
    let mut quoted = false;
    line.split(|one| {
        quoted ^= one == '"';
        one == ';' && !quoted
    })
    .map(str::trim)
    .filter(|one| !one.is_empty())
    .collect()
}

fn statement(graph: &mut Graph, text: &str) -> Option<()> {
    let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    match word {
        "end" if rest.is_empty() => graph.leave(),
        "subgraph" => {
            let rest = rest.trim();
            let (id, title) = match rest.split_once('[') {
                Some((id, title)) => (id.trim(), title.strip_suffix(']')?),
                None => (rest, rest),
            };
            graph.enter(id, title)
        }
        // 群組自己的方向不支援，照整張圖的方向排
        "direction" => Direction::parse(rest.trim()).map(|_| ()),
        // 同名的節點接著一條線：略過整行圖會缺東西
        word if IGNORED.contains(&word) => (!rest.trim_start().starts_with(['-', '=', '<'])).then_some(()),
        _ => chain(graph, text),
    }
}

/// `A & B -->|字| C --> D`
fn chain(graph: &mut Graph, text: &str) -> Option<()> {
    let (mut from, mut rest) = nodes(graph, text)?;
    while !rest.is_empty() {
        let (link, after) = link(rest)?;
        let (to, after) = nodes(graph, after)?;
        for &start in &from {
            for &end in &to {
                graph.edge(Edge {
                    from: start,
                    to: end,
                    label: link.label.clone(),
                    stroke: link.stroke,
                    head: link.head,
                    tail: link.tail,
                })?;
            }
        }
        from = to;
        rest = after;
    }
    Some(())
}

/// 用 `&` 接起來的節點，回傳它們與後面剩下的字
fn nodes<'a>(graph: &mut Graph, text: &'a str) -> Option<(Vec<usize>, &'a str)> {
    let mut found = Vec::new();
    let mut rest = text.trim_start();
    loop {
        let (index, after) = node(graph, rest)?;
        found.push(index);
        rest = after.trim_start();
        match rest.strip_prefix('&') {
            Some(more) => rest = more.trim_start(),
            None => return Some((found, rest)),
        }
    }
}

fn node<'a>(graph: &mut Graph, text: &'a str) -> Option<(usize, &'a str)> {
    // 名稱裡可以有 `-`，但 `-->`、`-.` 是線的開頭
    let end = text
        .char_indices()
        .find(|&(at, one)| {
            let joined = one == '-'
                && text
                    .get(at.saturating_add(1)..)
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(char::is_alphanumeric);
            !(one.is_alphanumeric() || one == '_' || joined)
        })
        .map_or(text.len(), |(at, _)| at);
    let (name, mut rest) = text.split_at_checked(end)?;
    if name.is_empty() {
        return None;
    }
    let mut drawn = None;
    if let Some((open, close, shape)) = SHAPES.iter().find(|(open, ..)| rest.starts_with(open)) {
        // `@{ shape: … }` 是另一套寫法，不支援
        if *open == "@{" {
            return None;
        }
        let inner = rest.get(open.len()..)?;
        // 引號裡可以有結尾的符號
        let skip = match inner.trim_start().strip_prefix('"') {
            Some(quoted) => inner.len().checked_sub(quoted.len())?.checked_add(quoted.find('"')?)?,
            None => 0,
        };
        let stop = skip.checked_add(inner.get(skip..)?.find(close)?)?;
        drawn = Some((svg::label(inner.get(..stop)?), *shape));
        rest = inner.get(stop.checked_add(close.len())?..)?;
    }
    if let Some(class) = rest.strip_prefix(":::") {
        rest = class.trim_start_matches(|one: char| one.is_alphanumeric() || one == '_' || one == '-');
    }
    Some((graph.node(name, drawn)?, rest))
}

struct Link {
    label: Vec<String>,
    stroke: Stroke,
    head: Mark,
    tail: Mark,
}

const fn is_line(one: char) -> bool {
    matches!(one, '-' | '=' | '.')
}

/// `-->`、`---`、`-.->`、`==>`、`<-->`、`--o`、`-->|字|`、`-- 字 -->`
fn link(text: &str) -> Option<(Link, &str)> {
    let tail = if text.starts_with('<') { Mark::Arrow } else { Mark::None };
    let text = text.strip_prefix('<').unwrap_or(text);
    let end = text.find(|one| !is_line(one)).unwrap_or(text.len());
    let (mut line, mut rest) = text.split_at_checked(end)?;
    if line.len() < 2 {
        return None;
    }
    let stroke = if line.contains('.') {
        Stroke::Dotted
    } else if line.starts_with('=') {
        Stroke::Thick
    } else {
        Stroke::Solid
    };
    let mut label = Vec::new();
    // 只有兩個字元又沒有箭頭的是「`--` 字 `-->`」的前半
    let opening = matches!(line, "--" | "==" | "-.") && !rest.starts_with(['>', 'o', 'x']);
    if opening {
        let closing = match stroke {
            Stroke::Solid => "--",
            Stroke::Thick => "==",
            Stroke::Dotted => ".-",
        };
        let at = rest.find(closing)?;
        label = svg::label(rest.get(..at)?);
        let after = rest.get(at..)?;
        let length = after.find(|one| !is_line(one)).unwrap_or(after.len());
        (line, rest) = after.split_at_checked(length)?;
        if line.len() < 2 {
            return None;
        }
    }
    let mut marks = rest.chars();
    // `---oNode` 的 o 是記號；`--- orange` 前面有空格，不算
    let head = match marks.next() {
        Some('>') => Mark::Arrow,
        Some('o') => Mark::Circle,
        Some('x') => Mark::Cross,
        _ => Mark::None,
    };
    if head != Mark::None {
        rest = marks.as_str();
    }
    rest = rest.trim_start();
    if let Some(piped) = rest.strip_prefix('|') {
        let (inside, after) = piped.split_once('|')?;
        label = svg::label(inside);
        rest = after.trim_start();
    }
    Some((Link { label, stroke, head, tail }, rest))
}
