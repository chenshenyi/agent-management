//! SVG 的畫布，與沒有字型資訊時估字寬的方法。

use std::fmt::{self, Write as _};

/// Slint 畫 SVG 文字只用清單裡第一個找得到的字型，缺字時的後備沒有中日文字型，
/// 所以第一個自己就要有中文
const FAMILY: &str = "PingFang TC, Microsoft JhengHei, Noto Sans CJK TC, sans-serif";
pub const FONT: f32 = 13.0;
pub const LINE: f32 = 17.0;
/// 一行超過這麼寬就折
const WRAP: f32 = 190.0;

/// 估計值：全形字一個字寬，其他照常見的比例。寧可估寬，框大一點不要緊
pub fn width(text: &str) -> f32 {
    text.chars()
        .map(|one| match one {
            'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' | ' ' => 0.34,
            'm' | 'w' | 'M' | 'W' | '@' => 0.9,
            'A'..='Z' => 0.7,
            one if one >= '\u{2e80}' => 1.02,
            _ => 0.6,
        })
        .sum::<f32>()
        * FONT
}

/// 去掉引號、照 `<br>` 換行、太長的折行
pub fn label(text: &str) -> Vec<String> {
    let text = text.trim();
    let text = text.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).unwrap_or(text);
    let text = text.replace("<br/>", "\n").replace("<br />", "\n").replace("<br>", "\n").replace("\\n", "\n");
    let mut lines = Vec::new();
    for part in text.split('\n') {
        let mut line = String::new();
        for one in part.trim().chars() {
            line.push(one);
            if width(&line) > WRAP {
                // 英文在上一個空格斷，沒有空格（中文）就在這個字前面斷
                let cut = line.rfind(' ').unwrap_or_else(|| line.len().saturating_sub(one.len_utf8()));
                let rest = line.split_off(cut);
                lines.push(line);
                line = String::from(rest.trim_start());
            }
        }
        lines.push(line);
    }
    lines
}

/// 一段多行的字占的寬與高
pub fn size(lines: &[String]) -> (f32, f32) {
    let widest = lines.iter().map(|line| width(line)).fold(0.0, f32::max);
    let rows = f32::from(u16::try_from(lines.len()).unwrap_or(u16::MAX));
    (widest, rows * LINE)
}

fn escape(text: &str) -> String {
    text.chars()
        .filter(|one| !one.is_control())
        .map(|one| match one {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            other => other.to_string(),
        })
        .collect()
}

/// 線的一端畫什麼
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    None,
    Arrow,
    Cross,
    Circle,
}

#[derive(Debug, Clone, Copy)]
pub enum Anchor {
    Start,
    Middle,
}

/// 線與框先畫，線上的字最後畫；字底下的線挖掉（整張只有一個顏色，蓋不住）
#[derive(Debug, Default)]
pub struct Canvas {
    body: String,
    labels: String,
    holes: String,
}

impl Canvas {
    /// `shape` 是一個 SVG 元素的開頭（不含結尾的 `/>`）；`fill` 是底色的濃度
    pub fn shape(&mut self, shape: &str, fill: f32) {
        let _infallible: Result<(), fmt::Error> = writeln!(
            self.body,
            r##"<{shape} fill="#000" fill-opacity="{fill}" stroke="#000" stroke-opacity="0.55"/>"##
        );
    }

    /// `extra` 是線型之類的屬性
    pub fn line(&mut self, path: &str, extra: &str) {
        let _infallible: Result<(), fmt::Error> = writeln!(
            self.body,
            r##"<path d="{path}" fill="none" stroke="#000" stroke-opacity="0.7" {extra} mask="url(#gaps)"/>"##
        );
    }

    /// 箭頭之類實心的小東西
    pub fn solid(&mut self, path: &str) {
        let _infallible: Result<(), fmt::Error> =
            writeln!(self.body, r##"<path d="{path}" fill="#000" fill-opacity="0.8"/>"##);
    }

    /// 從 `from` 來的線在 `tip` 那一端的記號
    pub fn mark(&mut self, mark: Mark, from: (f32, f32), tip: (f32, f32)) {
        let (x, y) = tip;
        match mark {
            Mark::None => {}
            Mark::Arrow => self.solid(&arrow(from, tip)),
            Mark::Cross => {
                let path = format!("M{:.1} {:.1}l10 10m0 -10l-10 10", x - 5.0, y - 5.0);
                self.line(&path, r#"stroke-width="1.6""#);
            }
            Mark::Circle => self.shape(&format!(r#"circle cx="{x:.1}" cy="{y:.1}" r="4""#), 0.8),
        }
    }

    /// 以 (`x`, `y`) 為中心高度排好幾行
    pub fn text(&mut self, x: f32, y: f32, lines: &[String], anchor: Anchor) {
        let (_, height) = size(lines);
        let anchor = match anchor {
            Anchor::Start => "start",
            Anchor::Middle => "middle",
        };
        let mut baseline = height.mul_add(-0.5, y) + FONT;
        for line in lines {
            let _infallible: Result<(), fmt::Error> = writeln!(
                self.labels,
                r##"<text x="{x:.1}" y="{baseline:.1}" text-anchor="{anchor}" fill="#000">{}</text>"##,
                escape(line)
            );
            baseline += LINE;
        }
    }

    /// 壓在線上的字
    pub fn tag(&mut self, x: f32, y: f32, lines: &[String]) {
        let (wide, high) = size(lines);
        let _infallible: Result<(), fmt::Error> = writeln!(
            self.holes,
            r##"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="#000"/>"##,
            wide.mul_add(-0.5, x) - 3.0,
            high.mul_add(-0.5, y),
            wide + 6.0,
            high
        );
        self.text(x, y, lines, Anchor::Middle);
    }

    pub fn finish(self, left: f32, top: f32, wide: f32, high: f32) -> String {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{wide:.0}" height="{high:.0}" viewBox="{left:.1} {top:.1} {wide:.1} {high:.1}" font-family="{FAMILY}" font-size="{FONT}">
<defs><mask id="gaps" maskUnits="userSpaceOnUse" x="{left:.1}" y="{top:.1}" width="{wide:.1}" height="{high:.1}"><rect x="{left:.1}" y="{top:.1}" width="{wide:.1}" height="{high:.1}" fill="#fff"/>
{}</mask></defs>
{}{}</svg>"##,
            self.holes, self.body, self.labels
        )
    }
}

/// 從 `from` 指向 `to`、尖端在 `to` 的三角形
fn arrow(from: (f32, f32), to: (f32, f32)) -> String {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy).max(0.001);
    let (ux, uy) = (dx / length, dy / length);
    let back = (ux.mul_add(-9.0, to.0), uy.mul_add(-9.0, to.1));
    format!(
        "M{:.1} {:.1}L{:.1} {:.1}L{:.1} {:.1}Z",
        to.0,
        to.1,
        uy.mul_add(-4.5, back.0),
        ux.mul_add(4.5, back.1),
        uy.mul_add(4.5, back.0),
        ux.mul_add(-4.5, back.1)
    )
}
