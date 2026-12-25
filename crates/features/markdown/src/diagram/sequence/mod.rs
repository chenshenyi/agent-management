//! 循序圖：參與者一欄一個，訊息由上往下排。

mod parse;

use super::svg::{self, Anchor, Canvas, LINE, Mark};
use parse::{Script, Side, Step};

/// 相鄰兩欄中心的最小距離
const COLUMN: f32 = 130.0;

/// 開著的 `loop`、`alt`…
struct Frame {
    kind: String,
    text: String,
    top: f32,
    dividers: Vec<(f32, String)>,
}

struct Painter {
    canvas: Canvas,
    /// 每一欄的中心
    centers: Vec<f32>,
    y: f32,
    left: f32,
    right: f32,
    frames: Vec<Frame>,
    active: Vec<(usize, f32)>,
    number: usize,
}

/// 每一欄的中心：欄距要放得下名稱與相鄰兩欄之間的訊息
fn columns(script: &Script) -> Vec<f32> {
    let mut centers: Vec<f32> = Vec::with_capacity(script.actors.len());
    for (index, (_, name)) in script.actors.iter().enumerate() {
        let Some(&previous) = centers.last() else {
            centers.push(0.0);
            continue;
        };
        let before = index.saturating_sub(1);
        let names = script.actors.get(before).map_or(0.0, |one| svg::size(&one.1).0);
        let mut gap = COLUMN.max(f32::midpoint(names, svg::size(name).0) + 36.0);
        for step in &script.steps {
            match step {
                Step::Message { from, to, text, .. } => {
                    let joins = (*from).min(*to) == before && (*from).max(*to) == index;
                    let own = from == to && *from == before;
                    if joins || own {
                        gap = gap.max(svg::size(text).0 + 56.0);
                    }
                }
                Step::Note { side, first, last, text } => {
                    let beside = match side {
                        Side::Left => *first == index,
                        Side::Right => *first == before,
                        Side::Over => first == last && (*first == before || *first == index),
                    };
                    if beside {
                        gap = gap.max(svg::size(text).0 + 36.0);
                    }
                }
                Step::Open { .. } | Step::Divide(_) | Step::Close | Step::Activate(_) | Step::Deactivate(_) => {}
            }
        }
        centers.push(previous + gap);
    }
    centers
}

fn count(value: usize) -> f32 {
    f32::from(u16::try_from(value).unwrap_or(u16::MAX))
}

impl Painter {
    fn center(&self, actor: usize) -> f32 {
        self.centers.get(actor).copied().unwrap_or_default()
    }

    const fn extend(&mut self, left: f32, right: f32) {
        self.left = self.left.min(left);
        self.right = self.right.max(right);
    }

    fn actors(&mut self, script: &Script, height: f32) {
        for (index, (_, name)) in script.actors.iter().enumerate() {
            let (x, wide) = (self.center(index), (svg::size(name).0 + 24.0).max(80.0));
            let left = x - wide / 2.0;
            let rect = format!(r#"rect x="{left:.1}" y="{:.1}" width="{wide:.1}" height="{height:.1}" rx="4""#, self.y);
            self.canvas.shape(&rect, 0.07);
            self.canvas.text(x, self.y + height / 2.0, name, Anchor::Middle);
            self.extend(left, left + wide);
        }
    }

    fn message(&mut self, from: usize, to: usize, text: &[String], dotted: bool, head: Mark, numbered: bool) {
        self.number = self.number.saturating_add(1);
        let mut text = text.to_vec();
        if numbered && let Some(first) = text.first_mut() {
            *first = format!("{}. {first}", self.number);
        }
        let (wide, high) = svg::size(&text);
        let style = if dotted { r#"stroke-width="1.2" stroke-dasharray="4 3""# } else { r#"stroke-width="1.2""# };
        let (start, end) = (self.center(from), self.center(to));
        self.y += high + 8.0;
        let (before, tip) = if from == to {
            self.canvas.text(start + 8.0, self.y - high / 2.0 - 4.0, &text, Anchor::Start);
            let path = format!("M{start:.1} {:.1}H{:.1}V{:.1}H{start:.1}", self.y, start + 34.0, self.y + 18.0);
            self.canvas.line(&path, style);
            self.extend(start, start + wide.max(34.0) + 12.0);
            self.y += 18.0;
            ((start + 34.0, self.y), (start, self.y))
        } else {
            let middle = f32::midpoint(start, end);
            // 跨過中間參與者的訊息，字底下的生命線要挖掉
            self.canvas.tag(middle, self.y - high / 2.0 - 3.0, &text);
            self.canvas.line(&format!("M{start:.1} {:.1}H{end:.1}", self.y), style);
            self.extend(middle - wide / 2.0, middle + wide / 2.0);
            ((start, self.y), (end, self.y))
        };
        self.canvas.mark(head, before, tip);
        self.y += 12.0;
    }

    fn note(&mut self, side: Side, first: usize, last: usize, text: &[String]) {
        let (wide, high) = svg::size(text);
        let (mut wide, high) = (wide + 20.0, high + 10.0);
        let left = match side {
            Side::Left => self.center(first) - wide - 10.0,
            Side::Right => self.center(first) + 10.0,
            Side::Over => {
                if first != last {
                    wide = wide.max(self.center(last) - self.center(first) + 40.0);
                }
                f32::midpoint(self.center(first), self.center(last)) - wide / 2.0
            }
        };
        let rect = format!(r#"rect x="{left:.1}" y="{:.1}" width="{wide:.1}" height="{high:.1}""#, self.y);
        self.canvas.shape(&rect, 0.12);
        self.canvas.tag(left + wide / 2.0, self.y + high / 2.0, text);
        self.extend(left, left + wide);
        self.y += high + 12.0;
    }

    /// 框的左右照目前整張圖的範圍，越裡面的越往內縮
    fn close(&mut self) {
        let Some(frame) = self.frames.pop() else {
            return;
        };
        if frame.kind.is_empty() {
            return;
        }
        let inset = count(self.frames.len()) * 6.0;
        let (left, right) = (self.centers.first().copied().unwrap_or_default(), self.centers.last().copied());
        let (left, right) = (left - 56.0 + inset, right.unwrap_or_default() + 56.0 - inset);
        let rect = format!(
            r#"rect x="{left:.1}" y="{:.1}" width="{:.1}" height="{:.1}" stroke-dasharray="3 3""#,
            frame.top,
            right - left,
            self.y - frame.top
        );
        self.canvas.shape(&rect, 0.0);
        let kind = [frame.kind];
        let tab = svg::size(&kind).0 + 14.0;
        let label = format!(r#"rect x="{left:.1}" y="{:.1}" width="{tab:.1}" height="{LINE}""#, frame.top);
        self.canvas.shape(&label, 0.12);
        self.canvas.text(left + 7.0, frame.top + LINE / 2.0, &kind, Anchor::Start);
        if !frame.text.is_empty() {
            let text = [format!("[{}]", frame.text)];
            let middle = f32::midpoint(left + tab, right);
            self.canvas.tag(middle, frame.top + LINE / 2.0 + 1.0, &text);
            let wide = svg::size(&text).0;
            self.extend(middle - wide / 2.0, middle + wide / 2.0);
        }
        for (y, text) in frame.dividers {
            self.canvas.line(&format!("M{left:.1} {y:.1}H{right:.1}"), r#"stroke-width="1" stroke-dasharray="3 3""#);
            if !text.is_empty() {
                self.canvas.tag(f32::midpoint(left, right), y + LINE / 2.0 + 2.0, &[format!("[{text}]")]);
            }
        }
        self.extend(left, right);
        self.y += 10.0;
    }

    fn deactivate(&mut self, actor: usize) {
        let Some(at) = self.active.iter().rposition(|one| one.0 == actor) else {
            return;
        };
        let (_, top) = self.active.remove(at);
        let rect = format!(
            r#"rect x="{:.1}" y="{top:.1}" width="9" height="{:.1}" mask="url(#gaps)""#,
            self.center(actor) - 4.5,
            (self.y - 12.0 - top).max(10.0)
        );
        self.canvas.shape(&rect, 0.2);
    }

    fn step(&mut self, step: &Step, numbered: bool) {
        match step {
            Step::Message { from, to, text, dotted, head } => {
                self.message(*from, *to, text, *dotted, *head, numbered);
            }
            Step::Note { side, first, last, text } => self.note(*side, *first, *last, text),
            Step::Open { kind, text } => {
                let frame = Frame { kind: kind.clone(), text: text.clone(), top: self.y, dividers: Vec::new() };
                self.frames.push(frame);
                if !kind.is_empty() {
                    self.y += LINE + 8.0;
                }
            }
            Step::Divide(text) => {
                let y = self.y;
                if let Some(frame) = self.frames.last_mut() {
                    frame.dividers.push((y, text.clone()));
                }
                self.y += LINE + 8.0;
            }
            Step::Close => self.close(),
            // 啟動條從上一則訊息的高度開始
            Step::Activate(actor) => self.active.push((*actor, self.y - 12.0)),
            Step::Deactivate(actor) => self.deactivate(*actor),
        }
    }
}

pub fn draw(body: &[&str]) -> Option<String> {
    let script = parse::parse(body)?;
    let mut painter = Painter {
        canvas: Canvas::default(),
        centers: columns(&script),
        y: 0.0,
        left: 0.0,
        right: 0.0,
        frames: Vec::new(),
        active: Vec::new(),
        number: 0,
    };
    let height = script.actors.iter().map(|one| svg::size(&one.1).1).fold(0.0, f32::max) + 14.0;
    let top = if script.title.is_empty() { 0.0 } else { -svg::size(&script.title).1 - 10.0 };
    painter.actors(&script, height);
    painter.y = height + 6.0;
    for step in &script.steps {
        painter.step(step, script.numbered);
    }
    while let Some(&(actor, _)) = painter.active.last() {
        painter.deactivate(actor);
    }
    let bottom = painter.y + 4.0;
    for index in 0..script.actors.len() {
        let x = painter.center(index);
        painter.canvas.line(&format!("M{x:.1} {height:.1}V{bottom:.1}"), r#"stroke-width="0.6""#);
    }
    painter.y = bottom;
    painter.actors(&script, height);
    let (left, right) = (painter.left - 6.0, painter.right + 6.0);
    if !script.title.is_empty() {
        painter.canvas.text(f32::midpoint(left, right), top / 2.0, &script.title, Anchor::Middle);
    }
    Some(painter.canvas.finish(left, top - 6.0, right - left, bottom + height - top + 12.0))
}
