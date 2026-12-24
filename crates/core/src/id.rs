//! 命令列用代號的開頭指定一項。

use crate::trf;

/// `id` 以 `prefix` 開頭的那一個；沒有時的說明由 `missing` 給
///
/// # Errors
///
/// 沒有，或不只一個。
pub fn unique<T>(
    all: impl IntoIterator<Item = T>,
    prefix: &str,
    id: impl Fn(&T) -> &str,
    missing: impl FnOnce() -> String,
) -> Result<T, String> {
    let mut matching = all.into_iter().filter(|one| !prefix.is_empty() && id(one).starts_with(prefix));
    match (matching.next(), matching.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => Err(missing()),
        (Some(_), Some(_)) => Err(trf!("{prefix} matches more than one; give more of it", prefix)),
    }
}
