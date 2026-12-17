//! 右側欄選到的那一列的底色：選到的路徑與它的每一層上層各自畫一層半透明的底色，
//! 底色蓋住各自底下的所有列，疊在一起的層數越多越深，看得出巢狀。

/// `row` 這一列疊了幾層底色。`selected` 是選到的路徑，空字串代表沒選；
/// `nested` 為假（平行列出）時只有選到的那一列本身有底色
pub fn shade(row: &str, selected: &str, nested: bool) -> usize {
    if selected.is_empty() {
        return 0;
    }
    if !nested {
        return usize::from(row == selected);
    }
    let covers = |layer: &str| row == layer || row.strip_prefix(layer).is_some_and(|rest| rest.starts_with('/'));
    let mut layer = String::new();
    let mut count = 0;
    for part in selected.split('/') {
        if !layer.is_empty() {
            layer.push('/');
        }
        layer.push_str(part);
        count += usize::from(covers(&layer));
    }
    count
}

#[cfg(test)]
mod tests {
    use super::shade;

    #[test]
    fn each_ancestor_adds_a_layer_over_everything_below_it() {
        let selected = "src/deep/a.txt";
        let layers: Vec<_> =
            ["README.md", "src", "src/other.rs", "src/deep", "src/deep/b.txt", "src/deep/a.txt", "srcx"]
                .iter()
                .map(|row| shade(row, selected, true))
                .collect();
        assert_eq!(layers, [0, 1, 1, 2, 2, 3, 0]);
    }

    #[test]
    fn flat_lists_and_no_selection() {
        assert_eq!(shade("a/b", "a/b", false), 1);
        assert_eq!(shade("a/c", "a/b", false), 0);
        assert_eq!(shade("a/b", "", true), 0);
    }
}
