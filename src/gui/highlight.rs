//! 語法上色接到畫面：挑啟用中的語言、把 diff 的行分段上色、片段變成 `StyledText`。

use std::cell::RefCell;
use std::fs;
use std::iter;
use std::sync::Arc;
use std::time::SystemTime;

use am_diff::{Kind as LineKind, Line};
use am_highlight::embed::{self, Language};
use am_highlight::{Definition, Kind, files};
use slint::{Color, ComponentHandle as _, StyledText};

use crate::actions::Context;
use crate::actions::plugins;
use crate::gui::ui::{AppWindow, Theme};

/// 裡面會夾著別種語言的副檔名
const MARKDOWN: [&str; 2] = ["md", "markdown"];

/// 一行的片段；空的是不上色
pub type Spans = Vec<(String, Kind)>;

fn hex(color: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.red(), color.green(), color.blue())
}

/// 每一種片段用 `Theme` 的哪個顏色
macro_rules! palette {
    ($($kind:ident => $field:ident, $getter:ident);* $(;)?) => {
        /// 上色用的顏色（取自 `Theme`，深色與淺色不同）；跟一般文字同色的不留，畫面少切幾段
        #[derive(Debug, Default, Clone, PartialEq, Eq)]
        pub struct Palette {
            $($field: Option<String>,)*
            /// 回覆裡行內程式碼的顏色
            pub inline_code: String,
        }

        impl Palette {
            pub fn read(window: &AppWindow) -> Self {
                let theme = window.global::<Theme<'_>>();
                let plain = theme.get_text();
                let shown = |color: Color| (color != plain).then(|| hex(color));
                Self { $($field: shown(theme.$getter()),)* inline_code: hex(theme.get_inline_code()) }
            }

            fn of(&self, kind: Kind) -> Option<&str> {
                match kind {
                    Kind::Plain => None,
                    $(Kind::$kind => self.$field.as_deref(),)*
                }
            }
        }
    };
}

palette! {
    Keyword => keyword, get_syntax_keyword;
    Text => text, get_syntax_text;
    Comment => comment, get_syntax_comment;
    Number => number, get_syntax_number;
    Boolean => boolean, get_syntax_boolean;
    Type => type_name, get_syntax_type;
    Namespace => namespace, get_syntax_namespace;
    Function => function, get_syntax_function;
    Macro => macro_name, get_syntax_macro;
    Attribute => attribute, get_syntax_attribute;
    Key => key, get_syntax_key;
    Link => link, get_syntax_link;
    Tag => tag, get_syntax_tag;
    Heading => heading, get_syntax_heading;
    Operator => operator, get_syntax_operator;
    Reference => reference, get_syntax_reference;
}

/// 啟用中的語言，與畫面現在用的顏色
#[derive(Debug, Default)]
pub struct Languages {
    definitions: Vec<Definition>,
    pub palette: Palette,
}

/// 讀一次留著；安裝、解除安裝或停用清單變了才重讀（跟 `addons` 一樣只看記號的修改時間）
#[derive(Debug, Default)]
pub struct Cache(RefCell<Option<(Stamp, Arc<Languages>)>>);

type Stamp = (Option<SystemTime>, Vec<String>, Palette);

impl Cache {
    /// 顏色也算在依據裡：換了深淺色就重做
    pub fn current(&self, context: &Context, window: &AppWindow) -> Arc<Languages> {
        let changed = fs::metadata(plugins::changed_marker(context)).and_then(|one| one.modified()).ok();
        let palette = Palette::read(window);
        let stamp = (changed, context.config.plugins.disabled.clone(), palette.clone());
        let mut held = self.0.borrow_mut();
        if let Some((seen, languages)) = held.as_ref()
            && *seen == stamp
        {
            return Arc::clone(languages);
        }
        let languages = Arc::new(Languages::enabled(context, palette));
        *held = Some((stamp, Arc::clone(&languages)));
        languages
    }
}

impl Languages {
    /// 市集裝的排在前面（同一個副檔名以它為準）
    fn enabled(context: &Context, palette: Palette) -> Self {
        let installed = plugins::languages(context);
        let definitions = installed.iter().filter_map(|text| Definition::load(text).ok()).collect();
        Self { definitions, palette }
    }

    fn find(&self, name: &str) -> Option<Language<'_>> {
        self.definitions.iter().find_map(|one| one.extension_for(name).map(|extension| (one, extension)))
    }

    /// 一整份內容。`name` 是副檔名或語言名稱；沒有對應的語言就回傳 `None`
    pub fn color(&self, name: &str, lines: &[&str]) -> Option<Vec<Spans>> {
        self.color_part(name, lines, true)
    }

    /// `top` 是 `lines` 從檔案第一行開始（diff 的一段可能在中間）
    fn color_part(&self, name: &str, lines: &[&str], top: bool) -> Option<Vec<Spans>> {
        let base = self.find(name)?;
        if !MARKDOWN.contains(&base.1) {
            return Some(base.0.highlight(base.1, lines));
        }
        // 夾在裡面的語言用裝好的那一種；沒裝的照 markdown 上色
        let (mut names, mut languages, mut parts) = (Vec::new(), Vec::new(), Vec::new());
        for (range, inner) in am_markdown::embedded(&lines.join("\n"), top) {
            let known = names.iter().position(|one| *one == inner);
            let index = known.or_else(|| {
                languages.push(self.find(inner)?);
                names.push(inner);
                names.len().checked_sub(1)
            });
            parts.extend(index.map(|index| (range, index)));
        }
        Some(embed::highlight(base, lines, &languages, &parts))
    }

    /// 一個檔案的內容，照路徑挑語言；沒有副檔名的腳本看第一行的 `#!`
    pub fn file(&self, path: &str, lines: &[&str], top: bool) -> Option<Vec<Spans>> {
        let by_name = self.color_part(files::name(path), lines, top);
        by_name.or_else(|| files::shebang(lines.first()?).and_then(|name| self.color(&name, lines)))
    }

    fn fill(&self, lines: &[Line], rows: &[usize], path: &str, found: &mut [Spans]) {
        let texts: Vec<String> =
            rows.iter().filter_map(|&row| lines.get(row)).map(|line| line.text.replace('\t', "    ")).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let first = rows.first().and_then(|&row| lines.get(row));
        let top = first.is_some_and(|line| line.new.or(line.old) == Some(1));
        let Some(colored) = self.file(path, &texts, top) else {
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

/// 有沒有任何要上色的片段
pub fn colored(spans: &[(String, Kind)]) -> bool {
    spans.iter().any(|(_, kind)| *kind != Kind::Plain)
}

/// 一行的 markdown。開頭的零寬空白讓縮排與行首符號照字面顯示
pub fn markup(spans: &[(String, Kind)], palette: &Palette) -> String {
    let parts = spans.iter().map(|(text, kind)| {
        let text = am_markdown::escape(text);
        palette.of(*kind).map_or_else(|| text.clone(), |color| format!("<font color=\"{color}\">{text}</font>"))
    });
    iter::once("\u{200b}".to_owned()).chain(parts).collect()
}

pub fn styled(markdown: &str, plain: &str) -> StyledText {
    StyledText::from_markdown(markdown).unwrap_or_else(|_| StyledText::from_plain_text(plain))
}

#[cfg(test)]
mod tests {
    use am_highlight::Kind;

    use am_diff::contents;

    use super::{Definition, Languages, Palette, split};

    fn languages(all: &[&str]) -> Languages {
        // 字串的規則就夠分辨內嵌的那一段是不是用它自己的語言上色
        let definitions = all.iter().map(|one| {
            let rules = if *one == "md" { "" } else { "[[rules]]\nkind = 'string'\nstart = '\"'\nend = '\"'" };
            Definition::parse(&format!("extensions = [\"{one}\"]\n{rules}")).unwrap()
        });
        Languages { definitions: definitions.collect(), palette: Palette::default() }
    }

    #[test]
    fn markdown_uses_the_installed_languages_for_what_it_embeds() {
        let color = |all: &[&str], source: &str, path: &str, text: &str| {
            let rows = languages(all).lines(&contents(source.as_bytes()), path);
            rows.into_iter().flatten().find(|(one, _)| one.contains(text)).map(|(_, kind)| kind)
        };
        let source = "---\nname: \"b\"\n---\n\n<p title=\"x\">y</p>\n";
        assert_eq!(color(&["md", "yaml", "html"], source, "/a/README.md", "\"b\""), Some(Kind::Text));
        assert_eq!(color(&["md", "yaml", "html"], source, "/a/README.md", "\"x\""), Some(Kind::Text));
        // 沒裝那種語言就照 markdown
        assert_eq!(color(&["md"], source, "/a/README.md", "\"b\""), Some(Kind::Plain));
        assert_eq!(color(&["md", "toml"], "+++\na = \"b\"\n+++\n", "/a/b.md", "\"b\""), Some(Kind::Text));
        // diff 從檔案中間開始：`---` 只是分隔線
        let diff = "@@ -9,3 +9,3 @@\n ---\n a: \"b\"\n ---\n";
        let rows = languages(&["md", "yaml"]).lines(&am_diff::parse(diff), "/a/README.md");
        assert!(!rows.iter().flatten().any(|(_, kind)| *kind == Kind::Text), "{rows:?}");
    }

    #[test]
    fn cmake_lists_use_the_cmake_language_instead_of_their_extension() {
        let found = languages(&["txt", "cmake"]).file("/a/CMakeLists.txt", &["x"], true);
        assert!(found.is_some());
        assert!(languages(&["txt"]).file("/a/CMakeLists.txt", &["x"], true).is_none());
    }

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
