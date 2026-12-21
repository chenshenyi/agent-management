//! 語法上色接到畫面：挑啟用中的語言、把 diff 的行分段上色、片段變成 `StyledText`。

use std::cell::RefCell;
use std::fs;
use std::iter;
use std::sync::Arc;
use std::time::SystemTime;

use am_diff::{Kind as LineKind, Line};
use am_highlight::{BUILT_IN, Definition, Kind};
use slint::StyledText;

use crate::actions::Context;
use crate::actions::plugins;
use crate::model::plugins as plugins_model;

/// 一行的片段；空的是不上色
pub type Spans = Vec<(String, Kind)>;

/// 啟用中的語言
#[derive(Debug, Default)]
pub struct Languages(Vec<Definition>);

/// 讀一次留著；安裝、解除安裝或停用清單變了才重讀（跟 `addons` 一樣只看記號的修改時間）
#[derive(Debug, Default)]
pub struct Cache(RefCell<Option<(Stamp, Arc<Languages>)>>);

type Stamp = (Option<SystemTime>, Vec<String>);

impl Cache {
    pub fn current(&self, context: &Context) -> Arc<Languages> {
        let changed = fs::metadata(plugins::changed_marker(context)).and_then(|one| one.modified()).ok();
        let stamp = (changed, context.config.plugins.disabled.clone());
        let mut held = self.0.borrow_mut();
        if let Some((seen, languages)) = held.as_ref()
            && *seen == stamp
        {
            return Arc::clone(languages);
        }
        let languages = Arc::new(Languages::enabled(context));
        *held = Some((stamp, Arc::clone(&languages)));
        languages
    }
}

impl Languages {
    /// 市集裝的排在前面（同一個副檔名以它為準）
    fn enabled(context: &Context) -> Self {
        let config = &context.config;
        let installed = plugins::languages(context);
        let built_in = BUILT_IN.iter().filter(|(id, _)| plugins_model::enabled(config, id)).map(|&(_, text)| text);
        let installed = installed.iter().map(String::as_str).filter(|_| config.enabled("highlight"));
        Self(installed.chain(built_in).filter_map(|text| Definition::parse(text).ok()).collect())
    }

    /// `name` 是副檔名或語言名稱；沒有對應的語言就回傳 `None`
    pub fn color(&self, name: &str, lines: &[&str]) -> Option<Vec<Spans>> {
        let (definition, extension) =
            self.0.iter().find_map(|one| one.extension_for(name).map(|extension| (one, extension)))?;
        Some(definition.highlight(extension, lines))
    }

    /// 檔案路徑的語言：副檔名，沒有的用檔名（`Makefile`）
    fn name(path: &str) -> &str {
        let file = path.rsplit('/').next().unwrap_or(path);
        file.rsplit_once('.').map_or(file, |(_, extension)| extension)
    }

    fn fill(&self, lines: &[Line], rows: &[usize], path: &str, found: &mut [Spans]) {
        let texts: Vec<String> =
            rows.iter().filter_map(|&row| lines.get(row)).map(|line| line.text.replace('\t', "    ")).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let Some(colored) = self.color(Self::name(path), &texts) else {
            return;
        };
        for (&row, spans) in rows.iter().zip(colored) {
            if let Some(slot) = found.get_mut(row) {
                *slot = spans;
            }
        }
    }

    /// 檔案內容或 diff 的每一行。`path` 是單一檔案的路徑；commit 用各檔案的標頭。
    /// 刪掉的行與其他行分開上色，沒收尾的字串才不會互相影響
    pub fn lines(&self, lines: &[Line], path: &str) -> Vec<Spans> {
        let mut found = vec![Spans::new(); lines.len()];
        let mut path = path.to_owned();
        let (mut kept, mut removed) = (Vec::new(), Vec::new());
        for (row, line) in lines.iter().enumerate() {
            match line.kind {
                LineKind::Context | LineKind::Added => kept.push(row),
                LineKind::Removed => removed.push(row),
                LineKind::Note | LineKind::File => {
                    for rows in [&mut kept, &mut removed] {
                        self.fill(lines, rows, &path, &mut found);
                        rows.clear();
                    }
                    if line.kind == LineKind::File {
                        path.clone_from(&line.text);
                    }
                }
            }
        }
        for rows in [kept, removed] {
            self.fill(lines, &rows, &path, &mut found);
        }
        found
    }
}

/// 折行後的每一列分到原本那一行的哪些片段。`widths` 是每一列的字數，`lines` 是折行前各行的片段與字數
pub fn split(lines: &[(&[(String, Kind)], usize)], widths: &[usize]) -> Vec<Spans> {
    let mut lines = lines.iter();
    let mut current = lines.next();
    let mut left = current.map_or(0, |&(_, total)| total);
    let mut spans = current.map(|&(spans, _)| spans.iter());
    let mut partial: Option<(String, Kind)> = None;
    widths
        .iter()
        .map(|&width| {
            let mut row = Spans::new();
            let mut wanted = width;
            while wanted > 0 {
                let Some((text, kind)) = partial.take().or_else(|| spans.as_mut().and_then(Iterator::next).cloned())
                else {
                    break;
                };
                let cut = text.char_indices().nth(wanted).map_or(text.len(), |(index, _)| index);
                let (now, later) = text.split_at(cut);
                wanted = wanted.saturating_sub(now.chars().count());
                row.push((now.to_owned(), kind));
                if !later.is_empty() {
                    partial = Some((later.to_owned(), kind));
                }
            }
            left = left.saturating_sub(width);
            if left == 0 {
                current = lines.next();
                left = current.map_or(0, |&(_, total)| total);
                spans = current.map(|&(next, _)| next.iter());
                partial = None;
            }
            row
        })
        .collect()
}

/// 深色與淺色底都讀得到的顏色
const fn color(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Plain => None,
        Kind::Keyword => Some("#b05cc0"),
        Kind::Text => Some("#3d9355"),
        Kind::Comment => Some("#85858d"),
        Kind::Number => Some("#b87a1e"),
        Kind::Type => Some("#1f8fa6"),
        Kind::Function => Some("#3f7fd6"),
    }
}

/// 有沒有任何要上色的片段
pub fn colored(spans: &[(String, Kind)]) -> bool {
    spans.iter().any(|(_, kind)| *kind != Kind::Plain)
}

/// 一行的 markdown。開頭的零寬空白讓縮排與行首符號照字面顯示
pub fn markup(spans: &[(String, Kind)]) -> String {
    let parts = spans.iter().map(|(text, kind)| {
        let text = am_markdown::escape(text);
        color(*kind).map_or_else(|| text.clone(), |color| format!("<font color=\"{color}\">{text}</font>"))
    });
    iter::once("\u{200b}".to_owned()).chain(parts).collect()
}

pub fn styled(markdown: &str, plain: &str) -> StyledText {
    StyledText::from_markdown(markdown).unwrap_or_else(|_| StyledText::from_plain_text(plain))
}

#[cfg(test)]
mod tests {
    use am_highlight::Kind;

    use super::split;

    #[test]
    fn wrapped_rows_share_the_spans_of_their_line() {
        let first = [("ab".to_owned(), Kind::Keyword), ("cde".to_owned(), Kind::Plain)];
        let last = [("z".to_owned(), Kind::Text)];
        let found = split(&[(&first, 5), (&[], 0), (&last, 1)], &[3, 2, 0, 1]);
        let texts: Vec<Vec<&str>> =
            found.iter().map(|row| row.iter().map(|(text, _)| text.as_str()).collect()).collect();
        assert_eq!(texts, [vec!["ab", "c"], vec!["de"], vec![], vec!["z"]]);
    }
}
