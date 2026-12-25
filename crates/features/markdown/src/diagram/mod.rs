//! 把 mermaid 的一部分語法畫成 SVG：流程圖、循序圖、狀態圖。
//!
//! 只用黑色加透明度畫，顯示的那一邊把整張染成主題的文字色。
//! 不認得的圖種或任何一行看不懂就整張不畫（`None`），由呼叫端顯示原始碼，不畫出缺東西的圖。

mod graph;
mod sequence;
mod svg;

/// 超過就不畫：內容可能來自別人的 repo，排版時間要有上限
const MAX_BYTES: usize = 16 * 1024;
/// 一段長字可以被很多條線重複用到，畫出來太大的也不畫
const MAX_PICTURE: usize = 256 * 1024;

/// `source` 是 mermaid 區塊裡的文字
#[must_use]
pub fn svg(source: &str) -> Option<String> {
    if source.len() > MAX_BYTES {
        return None;
    }
    let lines: Vec<&str> =
        source.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("%%")).collect();
    let (head, body) = lines.split_first()?;
    let kind = head.split_whitespace().next()?.trim_end_matches(';');
    let picture = match kind {
        "flowchart" | "graph" => graph::flowchart(head, body),
        "stateDiagram" | "stateDiagram-v2" => graph::state(body),
        "sequenceDiagram" => sequence::draw(body),
        _ => None,
    };
    picture.filter(|one| one.len() <= MAX_PICTURE)
}

#[cfg(test)]
mod tests;
