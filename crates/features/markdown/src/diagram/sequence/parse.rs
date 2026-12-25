//! `sequenceDiagram` 的語法。

use super::super::svg::{self, Mark};

const MAX_ACTORS: usize = 20;
const MAX_STEPS: usize = 200;

#[derive(Debug, Clone, Copy)]
pub enum Side {
    Left,
    Right,
    Over,
}

#[derive(Debug)]
pub enum Step {
    Message {
        from: usize,
        to: usize,
        text: Vec<String>,
        dotted: bool,
        head: Mark,
    },
    Note {
        side: Side,
        first: usize,
        last: usize,
        text: Vec<String>,
    },
    Open {
        kind: String,
        text: String,
    },
    /// `else`、`and`、`option`
    Divide(String),
    Close,
    Activate(usize),
    Deactivate(usize),
}

#[derive(Debug, Default)]
pub struct Script {
    pub title: Vec<String>,
    pub actors: Vec<(String, Vec<String>)>,
    pub steps: Vec<Step>,
    pub numbered: bool,
}

/// 長的寫法排前面
const ARROWS: [(&str, bool, Mark); 8] = [
    ("-->>", true, Mark::Arrow),
    ("->>", false, Mark::Arrow),
    ("--x", true, Mark::Cross),
    ("--)", true, Mark::Arrow),
    ("-->", true, Mark::None),
    ("-x", false, Mark::Cross),
    ("-)", false, Mark::Arrow),
    ("->", false, Mark::None),
];

const BLOCKS: [&str; 6] = ["loop", "alt", "opt", "par", "critical", "break"];

impl Script {
    fn actor(&mut self, id: &str) -> Option<usize> {
        let id = id.trim();
        if id.is_empty() || id.contains(['<', '>']) {
            return None;
        }
        if let Some(index) = self.actors.iter().position(|one| one.0 == id) {
            return Some(index);
        }
        if self.actors.len() >= MAX_ACTORS {
            return None;
        }
        self.actors.push((id.to_owned(), svg::label(id)));
        self.actors.len().checked_sub(1)
    }

    fn push(&mut self, step: Step) -> Option<()> {
        (self.steps.len() < MAX_STEPS).then(|| self.steps.push(step))
    }

    fn declare(&mut self, rest: &str) -> Option<()> {
        let (id, name) = rest.split_once(" as ").map_or((rest, None), |(id, name)| (id, Some(name)));
        let index = self.actor(id)?;
        if let Some(name) = name {
            self.actors.get_mut(index)?.1 = svg::label(name);
        }
        Some(())
    }

    fn note(&mut self, rest: &str) -> Option<()> {
        let (place, text) = rest.split_once(':')?;
        let (side, names) = if let Some(names) = place.strip_prefix("over ") {
            (Side::Over, names)
        } else if let Some(names) = place.strip_prefix("left of ") {
            (Side::Left, names)
        } else {
            (Side::Right, place.strip_prefix("right of ")?)
        };
        let mut names = names.split(',');
        let first = self.actor(names.next()?)?;
        let last = match names.next() {
            Some(name) => self.actor(name)?,
            None => first,
        };
        let (first, last) = (first.min(last), first.max(last));
        self.push(Step::Note { side, first, last, text: svg::label(text) })
    }

    fn message(&mut self, line: &str) -> Option<()> {
        let (head_part, text) = line.split_once(':')?;
        // 最左邊出現的箭頭；同一個位置取最長的
        let (at, arrow, dotted, head) = ARROWS
            .iter()
            .filter_map(|&(arrow, dotted, head)| head_part.find(arrow).map(|at| (at, arrow, dotted, head)))
            .min_by_key(|&(at, arrow, ..)| (at, usize::MAX.saturating_sub(arrow.len())))?;
        let from = self.actor(head_part.get(..at)?)?;
        let target = head_part.get(at.checked_add(arrow.len())?..)?.trim();
        let (activate, deactivate) = (target.starts_with('+'), target.starts_with('-'));
        let to = self.actor(target.trim_start_matches(['+', '-']))?;
        self.push(Step::Message { from, to, text: svg::label(text), dotted, head })?;
        if activate {
            self.push(Step::Activate(to))?;
        }
        if deactivate {
            self.push(Step::Deactivate(from))?;
        }
        Some(())
    }
}

pub fn parse(body: &[&str]) -> Option<Script> {
    let mut script = Script::default();
    let mut depth = 0_usize;
    for line in body {
        let line = line.trim_end_matches(';').trim();
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match word {
            "participant" | "actor" => script.declare(rest)?,
            "autonumber" if rest.is_empty() => script.numbered = true,
            "title" | "title:" => script.title = svg::label(rest),
            "Note" | "note" => script.note(rest)?,
            "activate" => {
                let index = script.actor(rest)?;
                script.push(Step::Activate(index))?;
            }
            "deactivate" => {
                let index = script.actor(rest)?;
                script.push(Step::Deactivate(index))?;
            }
            "end" if rest.is_empty() => {
                depth = depth.checked_sub(1)?;
                script.push(Step::Close)?;
            }
            "else" | "and" | "option" if depth > 0 => script.push(Step::Divide(rest.to_owned()))?,
            // 底色區塊只是強調，不畫框
            "rect" => {
                depth = depth.checked_add(1)?;
                script.push(Step::Open { kind: String::new(), text: String::new() })?;
            }
            word if BLOCKS.contains(&word) => {
                depth = depth.checked_add(1)?;
                script.push(Step::Open { kind: word.to_owned(), text: rest.to_owned() })?;
            }
            _ => script.message(line)?,
        }
    }
    (depth == 0 && !script.actors.is_empty()).then_some(script)
}
