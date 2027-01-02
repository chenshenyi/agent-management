//! MR 分頁的狀態與搜尋：平常是目前分支的總覽，選了已合併、已關閉或打了字就只列找到的。
//! 打字先篩手上有的，按 Enter（或點「在網站上搜尋」那一列）才去問網站。

use std::collections::HashSet;
use std::path::Path;

use super::super::cards::age;
use super::super::{Key, referred};
use super::Requests;
use super::rows::{Shown, landed, open_request, pending, request};
use crate::actions::plugins::host;
use am_core::locale::tr;
use am_core::trf;
use am_forge::board::search::{FOUND, search};
use am_forge::board::{Board, Entry};
use am_forge::{Forge, MrState};
use am_plugin::{Action, Field, Query, Response, TabRow};

const STATES: [(&str, MrState); 3] =
    [("filter:open", MrState::Open), ("filter:merged", MrState::Merged), ("filter:closed", MrState::Closed)];
/// 「在網站上搜尋」那一列
const SEARCH: &str = "search-site";

/// 一個 repo 在這個分頁上選了什麼
#[derive(Debug, Clone, Default)]
pub(super) struct Listing {
    state: MrState,
    text: String,
    /// 這些字要問網站；改了字就不算
    submitted: bool,
}

impl Listing {
    /// 只列找到的，目前分支的那些先收起來
    fn active(&self) -> bool {
        self.state != MrState::Open || !self.text.trim().is_empty()
    }

    /// 要問網站的字；手上開啟中的那些就夠了是 `None`
    fn asks(&self) -> Option<&str> {
        if self.submitted { Some(self.text.trim()) } else { (self.state != MrState::Open).then_some("") }
    }

    fn matches(&self, one: &Entry) -> bool {
        let text = self.text.trim().to_lowercase();
        [&one.reference, &one.title, &one.author].iter().any(|field| field.to_lowercase().contains(&text))
    }
}

/// 欄位的代號帶著是哪個 repo：晚到的字不會寫到別的上面
fn field(directory: &Path, forge: Forge) -> String {
    format!("find:{}:{}", host(forge), directory.display())
}

fn key(directory: &Path, forge: Forge, listing: &Listing, wanted: &str) -> Key {
    (directory.to_path_buf(), forge, format!("{} {wanted}", listing.state.name()))
}

fn chosen<'tab>(tab: &'tab Requests, directory: &Path) -> Option<&'tab Listing> {
    tab.listings.get(&(directory.to_path_buf(), tab.forge)).filter(|one| one.active())
}

/// 現在列的不是目前分支的總覽
pub(super) fn active(tab: &Requests, directory: &Path) -> bool {
    chosen(tab, directory).is_some()
}

/// 是這裡的動作就做掉；回傳接走了沒有
pub(super) fn act(tab: &mut Requests, directory: &Path, query: &Query) -> bool {
    let listing = tab.listings.entry((directory.to_path_buf(), tab.forge)).or_default();
    let Some(action) = query.action.as_deref() else {
        let clicked = query.item.as_deref() == Some(SEARCH);
        listing.submitted |= clicked;
        return clicked;
    };
    if let Some((_, state)) = STATES.iter().find(|(id, _)| *id == action) {
        listing.state = *state;
        return true;
    }
    let Some((how, _)) = action.split_once(':').filter(|(_, id)| *id == field(directory, tab.forge)) else {
        return false;
    };
    let text = query.input.clone().unwrap_or_default();
    let same = text.trim() == listing.text.trim();
    listing.submitted = !text.trim().is_empty() && (how == "submit" || (same && listing.submitted));
    listing.text = text;
    true
}

/// 該查的在背景查
pub(super) fn look(tab: &Requests, directory: &Path, again: bool) {
    let Some((listing, wanted)) = chosen(tab, directory).and_then(|one| Some((one, one.asks()?))) else {
        return;
    };
    let (top, forge, state, wanted) = (directory.to_path_buf(), tab.forge, listing.state, wanted.to_owned());
    let key = key(directory, forge, listing, &wanted);
    tab.desk.shelf.lists.refresh(&key, again, move || search(&top, forge, state, &wanted));
}

/// 找到的；沒有在找是 `None`
pub(super) fn view(tab: &Requests, directory: &Path, shown: Shown) -> Option<Response> {
    let listing = chosen(tab, directory)?;
    let mut response = Response::default();
    let mut rows = Vec::new();
    if let Some(wanted) = listing.asks() {
        let key = key(directory, tab.forge, listing, wanted);
        tab.desk.shelf.lists.tell(&key, &mut response);
        let (loading, found) = tab.desk.shelf.lists.known(&key);
        response.pending = loading;
        match found {
            Some(Ok(all)) => {
                if all.len() >= FOUND {
                    response.lines.push(trf!("Only the {count} MRs that changed last are listed", count = FOUND));
                }
                // 問的就是這些字：它連說明也找，標題裡不一定有，不再自己篩
                let fitting = all.iter().filter(|one| listing.submitted || listing.matches(one));
                rows.extend(fitting.map(|one| listed(one, listing.state, shown)));
            }
            Some(Err(problem)) => response.lines.push(problem),
            None => {}
        }
    }
    // 網站的搜尋不一定看作者與號碼：手上符合的接在後面，按了 Enter 才不會反而不見
    let known: HashSet<String> = rows.iter().map(|row| row.id.clone()).collect();
    rows.extend(here(tab, directory, listing, shown, &mut response).into_iter().filter(|row| !known.contains(&row.id)));
    if rows.is_empty() && !response.pending {
        response.lines.push(tr("No MRs found").to_owned());
    }
    if !listing.submitted && !listing.text.trim().is_empty() {
        let text = trf!("Search {name} for “{text}”", name = tab.forge.name(), text = listing.text.trim());
        rows.insert(0, TabRow { id: SEARCH.to_owned(), text, tone: "accent".to_owned(), ..TabRow::default() });
    }
    response.rows = rows;
    Some(response)
}

/// 手上已經有的裡面符合的：開啟中的看總覽，其他的看沒有搜尋時的那一份
fn here(tab: &Requests, directory: &Path, listing: &Listing, shown: Shown, response: &mut Response) -> Vec<TabRow> {
    if listing.state != MrState::Open {
        let all = tab.desk.shelf.lists.found(&key(directory, tab.forge, listing, "")).unwrap_or_default();
        return all.iter().filter(|one| listing.matches(one)).map(|one| listed(one, listing.state, shown)).collect();
    }
    let key = tab.key(directory);
    let (loading, found) = tab.desk.shelf.boards.known(&key);
    if !listing.submitted {
        tab.desk.shelf.boards.tell(&key, response);
        response.pending = loading;
        response.lines.extend(found.as_ref().and_then(|one| one.as_ref().err().cloned()));
    }
    found.and_then(Result::ok).map_or_default(|board| opened(&board, listing, shown))
}

fn listed(one: &Entry, state: MrState, shown: Shown) -> TabRow {
    let row = match state {
        MrState::Open | MrState::Draft => open_request(one, 0, shown),
        MrState::Merged => landed(one, 0, shown),
        MrState::Closed => request(one, 0, shown),
    };
    let parts = [row.detail.clone(), age(&one.updated)];
    let detail = parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
    referred("mr", one, TabRow { detail, ..row })
}

/// 總覽裡開啟中的，要處理的在前、照樣寫原因
fn opened(board: &Board, listing: &Listing, shown: Shown) -> Vec<TabRow> {
    let urgent = board.pending.iter().map(|one| (one, pending(one, shown)));
    let rest = board.rest().map(|one| (one, open_request(one, 0, shown)));
    let wanted = urgent.chain(rest).filter(|(one, _)| listing.matches(one));
    wanted.map(|(one, row)| referred("mr", one, TabRow { depth: 0, ..row })).collect()
}

/// 狀態的切換與搜尋框；改到一半的表單開著時不放
pub(super) fn controls(tab: &Requests, directory: &Path, response: &mut Response) {
    if tab.hands.get(directory).is_some_and(|hand| hand.editing.is_some()) {
        return;
    }
    let none = Listing::default();
    let listing = tab.listings.get(&(directory.to_path_buf(), tab.forge)).unwrap_or(&none);
    let option = |(id, state): (&str, MrState)| Action {
        section: "state".to_owned(),
        ..Action::new(id, state.label()).checked(listing.state == state)
    };
    response.filters = STATES.into_iter().map(option).collect();
    let id = field(directory, tab.forge);
    response.fields.insert(0, Field::search(&id, tr("Search by title, number or author"), &listing.text));
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use am_forge::board::pending::Reason;
    use am_forge::board::{Board, Entry};
    use am_plugin::{Query, Response};

    use super::super::desk::Shelf;
    use super::{Requests, SEARCH, act, active, controls, key, view};
    use crate::actions::Context;
    use crate::gui::addons::tabs::forge::mr::rows::Shown;

    fn entry(number: u64, title: &str) -> Entry {
        let (reference, url) = (format!("#{number}"), format!("https://github.com/o/r/pull/{number}"));
        Entry {
            reference,
            title: title.to_owned(),
            url,
            note: "lin".to_owned(),
            author: "lin".to_owned(),
            ..Entry::default()
        }
    }

    fn stage(root: &Path) -> (Requests, PathBuf) {
        let directory = root.join("repo");
        assert!(Command::new("git").args(["init", "-q", "-b", "main"]).arg(&directory).status().unwrap().success());
        let tab = Requests::new(Context::at(root), Shelf::default());
        let urgent = Entry { reasons: vec![Reason::ReviewRequested], ..entry(1, "Fix login") };
        let draft = Entry { author: "mei".to_owned(), note: "Draft".to_owned(), ..entry(2, "Faster lists") };
        let board = Board { pending: vec![urgent.clone()], requests: vec![urgent, draft], ..Board::default() };
        tab.desk.shelf.boards.put(tab.key(&directory), Ok(board));
        (tab, directory)
    }

    fn ask(tab: &mut Requests, directory: &Path, action: Option<&str>, item: &str, input: &str) -> Option<Response> {
        let text = |one: &str| Some(one.to_owned());
        let query = Query { action: action.and_then(text), item: text(item), input: text(input), ..Query::default() };
        assert!(act(tab, directory, &query), "{action:?} {item}");
        view(tab, directory, Shown::default())
    }

    fn texts(shown: &Response) -> Vec<&str> {
        shown.rows.iter().map(|row| row.text.as_str()).collect()
    }

    /// 已經查到的清單：`what` 是狀態與搜尋的字
    fn found(tab: &Requests, directory: &Path, wanted: &str, all: Vec<Entry>) {
        let listing = tab.listings.values().next().unwrap();
        tab.desk.shelf.lists.put(key(directory, tab.forge, listing, wanted), Ok(all));
    }

    #[test]
    fn typing_narrows_what_is_here_and_enter_asks_the_site() {
        let root = tempfile::tempdir().unwrap();
        let (mut tab, directory) = stage(root.path());
        let mut shown = Response::default();
        controls(&tab, &directory, &mut shown);
        let (on, field) = (shown.filters.iter().map(|one| one.checked).collect::<Vec<_>>(), shown.fields[0].id.clone());
        assert_eq!(on, [true, false, false]);
        let (set, submit) = (format!("set:{field}"), format!("submit:{field}"));

        let typed = ask(&mut tab, &directory, Some(&set), "", "LOGIN").unwrap();
        assert_eq!(texts(&typed), ["Search GitHub for “LOGIN”", "#1 Fix login"]);
        assert_eq!(typed.rows[1].detail, "Waiting for your review", "the reason stays");
        assert_eq!(texts(&ask(&mut tab, &directory, Some(&set), "", "mei").unwrap())[1], "#2 Faster lists", "a draft");
        // 網站連說明也找，它給的不再自己篩；手上符合的接在後面，不重複
        ask(&mut tab, &directory, None, SEARCH, "");
        let both = ["#9 Mentions mei", "#2 Faster lists"];
        found(&tab, &directory, "mei", vec![entry(9, "Mentions mei")]);
        assert_eq!(texts(&view(&tab, &directory, Shown::default()).unwrap()), both);
        found(&tab, &directory, "mei", vec![entry(9, "Mentions mei"), entry(2, "Faster lists")]);
        // 同樣的字再送一次（欄位離開時）不算改過；改了字就回到手上有的
        assert_eq!(texts(&ask(&mut tab, &directory, Some(&set), "", "mei").unwrap()), both);
        assert_eq!(texts(&ask(&mut tab, &directory, Some(&submit), "", "zzz").unwrap()), Vec::<&str>::new());
        assert_eq!(ask(&mut tab, &directory, Some(&set), "", "zz").unwrap().lines, ["No MRs found"]);
        assert!(ask(&mut tab, &directory, Some(&submit), "", " ").is_none(), "nothing to look for: the overview");
        assert!(!active(&tab, &directory));
    }

    #[test]
    fn a_row_offers_what_its_state_allows() {
        let root = tempfile::tempdir().unwrap();
        let (mut tab, directory) = stage(root.path());
        for (filter, offered) in
            [("filter:merged", &["web", "pick-ask", "revert-ask"][..]), ("filter:closed", &["web"])]
        {
            ask(&mut tab, &directory, Some(filter), "", "");
            found(&tab, &directory, "", vec![Entry { updated: "2026-01-01T00:00:00Z".to_owned(), ..entry(3, "t") }]);
            let shown = view(&tab, &directory, Shown::default()).unwrap();
            let row = &shown.rows[0];
            assert_eq!(row.menu.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), offered, "{filter}");
            assert!(row.detail.starts_with("lin · "), "{}", row.detail);
        }
        assert!(ask(&mut tab, &directory, Some("filter:open"), "", "").is_none());
        let other = Query { action: Some("set:find:github:/elsewhere".to_owned()), ..Query::default() };
        assert!(!act(&mut tab, &directory, &other), "typed for another repo");
    }
}
