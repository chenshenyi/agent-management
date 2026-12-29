//! 輸入框底下一行一行的字：上色，組字中的字畫底線。打字當下先沿用原本的顏色，停一下再整份重算。

use std::fmt;
use std::iter;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{Model as _, ModelRc, StyledText, Timer, TimerMode, VecModel};

use super::super::super::Gui;
use super::super::super::highlight::{self, Languages, Palette, Spans};
use super::super::super::ui::EditorLine;
use super::current_languages;
use super::edit::with_editor;
use am_highlight::Kind;

/// 停止打字多久才整份重新上色
const SETTLE: Duration = Duration::from_millis(120);

/// 組字中的字在第幾行、從第幾個字開始、幾個字
type Composing = (usize, usize, usize);

#[derive(Default)]
pub struct State {
    path: String,
    lines: Vec<String>,
    /// 跟 `lines` 一一對應
    spans: Vec<Spans>,
    rows: Rc<VecModel<EditorLine>>,
    composing: Option<Composing>,
    /// 畫的時候用的語言與顏色
    languages: Arc<Languages>,
    /// 內容每變一次加一：背景算好時已經又改過的不用
    revision: u64,
    settle: Timer,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State").field("path", &self.path).finish_non_exhaustive()
    }
}

/// 每個字的種類；沒有片段的一行是一般文字
fn kinds(line: &str, spans: &Spans) -> Vec<Kind> {
    if spans.is_empty() {
        return line.chars().map(|_| Kind::Plain).collect();
    }
    spans.iter().flat_map(|(text, kind)| text.chars().map(|_| *kind)).collect()
}

/// 相鄰同種類的字併成一段
fn grouped(letters: impl Iterator<Item = (char, Kind)>) -> Spans {
    let mut spans = Spans::new();
    for (letter, kind) in letters {
        match spans.last_mut() {
            Some((text, last)) if *last == kind => text.push(letter),
            _ => spans.push((letter.to_string(), kind)),
        }
    }
    spans
}

/// 改過的幾行先用原本的顏色：頭尾沒變的字照舊，中間新打的跟左邊那個字一樣
fn carried(old: &[String], spans: &[Spans], new: &[String]) -> Vec<Spans> {
    let before: Vec<char> = old.join("\n").chars().collect();
    let mut known = Vec::with_capacity(before.len());
    for (index, (line, colors)) in old.iter().zip(spans).enumerate() {
        if index > 0 {
            known.push(Kind::Plain);
        }
        known.extend(kinds(line, colors));
    }
    let after: Vec<char> = new.join("\n").chars().collect();
    let head = before.iter().zip(&after).take_while(|(one, other)| one == other).count();
    let rest = before.len().min(after.len()).saturating_sub(head);
    let tail = before.iter().rev().zip(after.iter().rev()).take(rest).take_while(|(one, other)| one == other).count();
    let left = head.checked_sub(1).and_then(|index| known.get(index)).copied().unwrap_or(Kind::Plain);
    let typed = after.len().saturating_sub(head).saturating_sub(tail);
    let colors = known
        .iter()
        .take(head)
        .copied()
        .chain(iter::repeat_n(left, typed))
        .chain(known.iter().skip(before.len().saturating_sub(tail)).copied());
    let letters: Vec<(char, Kind)> = after.iter().copied().zip(colors).collect();
    letters.split(|(letter, _)| *letter == '\n').map(|line| grouped(line.iter().copied())).collect()
}

/// 一行畫成什麼樣子
fn dressed(line: &str, spans: &Spans, composing: Option<(usize, usize)>, palette: &Palette) -> EditorLine {
    let plain = [(line.to_owned(), Kind::Plain)];
    let parts = if spans.is_empty() { &plain[..] } else { spans };
    let markup = match composing {
        Some((from, count)) => {
            let total = line.chars().count();
            let widths = [from, count, total.saturating_sub(from).saturating_sub(count)];
            let pieces = highlight::split(&[(parts, total)], &widths);
            let mut pieces = pieces.iter().map(|one| highlight::markup(one, palette));
            let mut next = || pieces.next().unwrap_or_default();
            let (left, inside, right) = (next(), next(), next());
            format!("{left}<u>{inside}</u>{right}")
        }
        None if highlight::colored(spans) => highlight::markup(spans, palette),
        None => return EditorLine { colored: false, styled: StyledText::default(), text: line.into() },
    };
    EditorLine { colored: true, styled: highlight::styled(&markup, line), text: line.into() }
}

impl State {
    fn dress(&self, index: usize, palette: &Palette) -> EditorLine {
        let empty = (String::new(), Spans::new());
        let line = self.lines.get(index).unwrap_or(&empty.0);
        let composing = self.composing.filter(|(row, ..)| *row == index).map(|(_, from, count)| (from, count));
        dressed(line, self.spans.get(index).unwrap_or(&empty.1), composing, palette)
    }

    fn redraw(&self, index: usize, palette: &Palette) {
        if index < self.rows.row_count() {
            self.rows.set_row_data(index, self.dress(index, palette));
        }
    }

    /// 只換有變的那幾行
    fn replace(&mut self, text: &str, composing: Option<Composing>, palette: &Palette) {
        let new: Vec<String> = text.split('\n').map(str::to_owned).collect();
        let head = self.lines.iter().zip(&new).take_while(|(one, other)| one == other).count();
        let rest = self.lines.len().min(new.len()).saturating_sub(head);
        let same = self.lines.iter().rev().zip(new.iter().rev()).take(rest);
        let tail = same.take_while(|(one, other)| one == other).count();
        let (old_end, new_end) = (self.lines.len().saturating_sub(tail), new.len().saturating_sub(tail));
        let changed = new.get(head..new_end).unwrap_or_default().to_vec();
        let spans = carried(
            self.lines.get(head..old_end).unwrap_or_default(),
            self.spans.get(head..old_end).unwrap_or_default(),
            &changed,
        );
        let spans = spans.into_iter().take(changed.len());
        drop(self.spans.splice(head..old_end, spans));
        drop(self.lines.splice(head..old_end, changed));
        let left = self.composing.take().map(|(row, ..)| row);
        self.composing = composing;
        for index in head..new_end {
            if index < old_end {
                self.redraw(index, palette);
            } else {
                self.rows.insert(index, self.dress(index, palette));
            }
        }
        for _ in new_end..old_end {
            self.rows.remove(new_end);
        }
        for index in left.into_iter().chain(composing.map(|(row, ..)| row)) {
            self.redraw(index, palette);
        }
    }
}

/// 換成一個檔案的內容
pub fn open(gui: &Gui, path: &Path, text: &str) {
    let languages = current_languages(gui);
    let rows = {
        let code = &mut gui.inspector.borrow_mut().edits.code;
        let revision = code.revision;
        *code =
            State { path: path.display().to_string(), revision, languages: Arc::clone(&languages), ..State::default() };
        code.replace(text, None, &languages.palette);
        ModelRc::from(Rc::clone(&code.rows))
    };
    with_editor(gui, |editor| editor.set_lines(rows));
    color(gui);
}

/// 不改了
pub fn close(gui: &Gui) {
    let code = &mut gui.inspector.borrow_mut().edits.code;
    *code = State { revision: code.revision.wrapping_add(1), ..State::default() };
}

/// 字變了；`preedit` 是輸入法組字中的字，還不在 `text` 裡，插在 `cursor`
pub fn typed(gui: &Rc<Gui>, text: &str, preedit: &str, cursor: usize) {
    let palette = current_languages(gui).palette.clone();
    let (before, after) = text.split_at_checked(cursor).unwrap_or((text, ""));
    let composing = (!preedit.is_empty()).then(|| {
        let line = before.rsplit('\n').next().unwrap_or_default();
        (before.matches('\n').count(), line.chars().count(), preedit.chars().count())
    });
    let code = &mut gui.inspector.borrow_mut().edits.code;
    code.replace(&[before, preedit, after].concat(), composing, &palette);
    code.revision = code.revision.wrapping_add(1);
    let weak = Rc::downgrade(gui);
    code.settle.start(TimerMode::SingleShot, SETTLE, move || {
        if let Some(later) = weak.upgrade() {
            color(&later);
        }
    });
}

/// 整份上色。上色的引擎不認得 tab：換成空格去算，再把原本的字放回來
fn colored(languages: &Languages, path: &str, lines: &[String]) -> Vec<Spans> {
    let spaced: Vec<String> = lines.iter().map(|line| line.replace('\t', " ")).collect();
    let texts: Vec<&str> = spaced.iter().map(String::as_str).collect();
    let Some(found) = languages.file(path, &texts, true) else {
        return vec![Spans::new(); lines.len()];
    };
    let restored = |(line, spans): (&String, Spans)| {
        if line.contains('\t') { grouped(line.chars().zip(kinds(line, &spans))) } else { spans }
    };
    lines.iter().zip(found).map(restored).collect()
}

/// 在背景把整份重新上色
fn color(gui: &Gui) {
    let languages = current_languages(gui);
    let (path, lines, revision) = {
        let code = &gui.inspector.borrow().edits.code;
        (code.path.clone(), code.lines.clone(), code.revision)
    };
    gui.background(
        move |_| colored(&languages, &path, &lines),
        move |done, spans| {
            let palette = current_languages(done).palette.clone();
            let code = &mut done.inspector.borrow_mut().edits.code;
            if code.revision != revision || spans.len() != code.lines.len() {
                return;
            }
            let changed: Vec<usize> = spans
                .iter()
                .zip(&code.spans)
                .enumerate()
                .filter(|(_, (new, old))| new != old)
                .map(|(row, _)| row)
                .collect();
            code.spans = spans;
            for row in changed {
                code.redraw(row, &palette);
            }
        },
    );
}

/// 換了深淺色、主題，或裝了別的語言才重畫
pub fn repaint(gui: &Gui) {
    let languages = current_languages(gui);
    {
        let code = &mut gui.inspector.borrow_mut().edits.code;
        if code.lines.is_empty() || Arc::ptr_eq(&code.languages, &languages) {
            return;
        }
        for row in 0..code.lines.len() {
            code.redraw(row, &languages.palette);
        }
        code.languages = languages;
    }
    color(gui);
}

#[cfg(test)]
mod tests {
    use super::{Kind, Palette, Spans, State, carried};

    fn spans(parts: &[(&str, Kind)]) -> Spans {
        parts.iter().map(|(text, kind)| ((*text).to_owned(), *kind)).collect()
    }

    fn owned(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|&line| line.to_owned()).collect()
    }

    #[test]
    fn what_is_typed_takes_the_colour_of_the_letter_before_it() {
        let old = [spans(&[("let", Kind::Keyword), (" a", Kind::Plain)])];
        let typed = carried(&owned(&["let a"]), &old, &owned(&["lets a"]));
        assert_eq!(typed, [spans(&[("lets", Kind::Keyword), (" a", Kind::Plain)])]);
        // 從中間換行
        let split = carried(&owned(&["let a"]), &old, &owned(&["le", "t a"]));
        assert_eq!(split, [spans(&[("le", Kind::Keyword)]), spans(&[("t", Kind::Keyword), (" a", Kind::Plain)])]);
    }

    #[test]
    fn rows_follow_the_text() {
        let mut state = State::default();
        let palette = Palette::default();
        for text in ["a\nb\nc", "a\nx\ny\nb\nc", "a\nc", "", "中文\n", "a\na\na", "a\na"] {
            state.replace(text, None, &palette);
            let rows: Vec<String> = slint::Model::iter(&*state.rows).map(|one| one.text.to_string()).collect();
            assert_eq!(rows.join("\n"), text);
            assert_eq!((state.lines.len(), state.spans.len()), (rows.len(), rows.len()));
        }
        // 組字中的字有底線，組完就沒有
        state.replace("a\n中a", Some((1, 0, 1)), &palette);
        assert!(slint::Model::row_data(&*state.rows, 1).unwrap().colored);
        state.replace("a\na", None, &palette);
        assert!(!slint::Model::row_data(&*state.rows, 1).unwrap().colored);
    }
}
