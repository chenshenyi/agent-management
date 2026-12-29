//! 把網站上自己的一則留言換成新的內容。

use super::unsure;
use crate::model::approval::{Item, kind};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_forge::api::Site;
use am_forge::{NO_ANSWER, pull::notes};

/// 換行的寫法與行尾的空白兩家網站各自會改，不算不一樣
fn same(one: &str, other: &str) -> bool {
    let plain = |text: &str| text.trim().lines().map(|line| line.trim_end().to_owned()).collect::<Vec<_>>();
    plain(one) == plain(other)
}

/// 先比對網站上現在的內容：開始編輯之後在別處改過的不蓋掉
pub fn update(item: &Item) -> Outcome<String> {
    let content = &item.content;
    let puzzled = || Problem::Refused(tr("This comment cannot be edited from here").to_owned());
    let forge = kind::forge(&item.kind).ok_or_else(puzzled)?;
    let (method, endpoint) = notes::place(forge, &content.target, &content.comment).ok_or_else(puzzled)?;
    let site = Site::named(&item.directory, forge, &content.repository);
    let now = notes::read(&site, &endpoint).map_err(Problem::Fatal)?;
    if !same(&now, &content.before) {
        let changed = tr(
            "Nothing was sent: this comment was changed on the website after you started editing it. Remove this card and edit it again.",
        );
        return Err(Problem::Refused(changed.to_owned()));
    }
    let url = notes::update(&site, (method, &endpoint), &content.body)
        .map_err(|reason| Problem::Fatal(if reason == NO_ANSWER.tr() { unsure(&reason) } else { reason }))?;
    Ok(format!("{}\n{url}", tr("Sent")))
}

#[cfg(test)]
mod tests {
    use super::same;

    #[test]
    fn only_what_the_site_changes_by_itself_is_ignored() {
        assert!(same("a  \r\nb\n", "a\nb"));
        assert!(!same("a\nb", "a\n b"));
    }
}
