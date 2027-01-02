//! 中間欄的 release 頁：看一個的說明與附檔、改它（見 [`one`]），或寫一個新的。要送的先寫在確認框裡，使用者同意才送。

mod one;

use std::collections::HashMap;
use std::path::PathBuf;

use super::super::cards::writing;
use super::super::place;
#[cfg(test)]
use super::super::send::Done;
use super::super::send::Sender;
use super::Shelf;
use crate::actions::Context;
use crate::actions::remote::release as prepare;
use crate::actions::remote::tracker::{Change, Onto};
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_plugin::{Action, Confirm, Field, Kind, Method, Plugin, Query, Response, TabRow};
use one::Sheet;

/// 這個功能的代號；不在側欄的任何分頁裡
pub const PAGE: &str = "release-page";
pub(super) const SHOW: &str = "show:";
pub(super) const NEW: &str = "new:";

type Place = (PathBuf, Forge);

/// 正在寫的；一個 repo 一份，看別的再回來還在
#[derive(Debug, Default)]
struct Draft {
    tag: String,
    title: String,
    notes: String,
    keep: bool,
    /// 程式換掉內容幾次了：寫在欄位的代號裡，換了代號框裡才是新的字
    round: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum View {
    One(String),
    New,
    /// 剛刪掉的
    Gone,
}

#[derive(Debug)]
pub struct Page {
    context: Context,
    shelf: Shelf,
    sender: Sender,
    reading: Option<(Place, View)>,
    drafts: HashMap<Place, Draft>,
    /// 改到一半的說明，照標籤；看別的再回來還在
    sheets: HashMap<(Place, String), Sheet>,
}

impl Draft {
    fn field(&self, name: &str) -> String {
        format!("{name}/{}", self.round)
    }

    fn set(&mut self, field: &str, text: String) {
        // 晚到的字（換掉內容之前打的）不算
        match field.split_once('/').filter(|(_, round)| *round == self.round.to_string()).map(|(name, _)| name) {
            Some("tag") => self.tag = text,
            Some("title") => self.title = text,
            Some("notes") => self.notes = text,
            _ => {}
        }
    }

    fn form(&self, forge: Forge, response: &mut Response) {
        tr("New release").clone_into(&mut response.summary);
        response.fields = vec![
            Field::named(Kind::Text, &self.field("tag"), tr("Tag"), &self.tag).example("v1.2.0"),
            Field::named(Kind::Text, &self.field("title"), tr("Title"), &self.title)
                .optional()
                .example(tr("The tag when empty")),
        ];
        if forge == Forge::GitHub {
            let hint = tr("Save it as a draft that is not public yet");
            response.fields.push(Field::check("keep", hint, self.keep));
        }
        let label = if self.keep { tr("Save draft…") } else { tr("Publish…") };
        let buttons = vec![
            Action::new("publish", label).checked(true),
            Action::new("list", tr("List commits since the last tag")),
        ];
        let card = writing("notes", (&self.field("notes"), tr("Notes (markdown)"), &self.notes), buttons);
        let field = card.field.map(|field| Field { tall: true, ..field });
        response.rows = vec![TabRow { field, ..card }];
    }
}

impl Page {
    pub(super) fn new(context: Context, shelf: Shelf) -> Self {
        Self {
            context,
            shelf,
            sender: Sender::default(),
            reading: None,
            drafts: HashMap::new(),
            sheets: HashMap::new(),
        }
    }

    /// 打開來寫；`tag` 空的而且還沒寫過，就先填最新的、還沒發過的標籤
    fn write(&mut self, place: Place, tag: &str) {
        let (top, forge) = &place;
        let draft = self.drafts.entry(place.clone()).or_default();
        let made = self.shelf.found(top, *forge).1.and_then(Result::ok).unwrap_or_default();
        let wanted = match tag {
            "" if draft.tag.is_empty() => prepare::next(top, &made).unwrap_or_default(),
            "" => draft.tag.clone(),
            tag => tag.to_owned(),
        };
        if draft.tag != wanted {
            draft.tag = wanted;
            draft.round = draft.round.wrapping_add(1);
        }
        self.reading = Some((place, View::New));
    }

    /// 要發的先寫進確認框
    fn question(sender: &mut Sender, (top, forge): &Place, draft: &Draft) -> Result<Confirm, String> {
        let tag = draft.tag.trim();
        if tag.is_empty() {
            return Err(tr("A release needs a tag").to_owned());
        }
        if draft.notes.trim().is_empty() {
            return Err(tr("Write the notes first").to_owned());
        }
        let existing = am_git::commit_of(top, &format!("refs/tags/{tag}"));
        let missing = existing.is_none();
        let commit = existing
            .or_else(|| am_git::commit_of(top, "HEAD"))
            .ok_or_else(|| tr("This repo has no commits yet").to_owned())?;
        let short: String = commit.chars().take(7).collect();
        let change = Change::release(tag, &draft.title, draft.notes.clone(), draft.keep, commit);
        let title = if draft.keep {
            trf!("Save a draft release on {name}?", name = forge.name())
        } else {
            trf!("Publish {tag} on {name}?", tag, name = forge.name())
        };
        let label = if draft.keep { tr("Save draft") } else { tr("Publish") };
        let name = if draft.title.trim().is_empty() { tag } else { draft.title.trim() };
        let text = format!("{name}\n{tag} · {short}\n\n{}", draft.notes);
        let asked = sender.ask((top, *forge), change, (title, text, label));
        let warning = if missing {
            trf!("There is no tag {tag} here. If the site does not have it either, it is made on {short}", tag, short)
        } else {
            String::new()
        };
        Ok(Confirm { warning, ..asked })
    }

    fn act_new(&mut self, place: &Place, query: &Query, response: &mut Response) {
        let draft = self.drafts.entry(place.clone()).or_default();
        let typed = query.input.clone().unwrap_or_default();
        match query.action.as_deref().unwrap_or_default() {
            "keep" => draft.keep = !draft.keep,
            "list" => match prepare::notes(&place.0, &draft.tag) {
                Ok((_, found)) if found.is_empty() => {
                    tr("There are no commits since the last tag").clone_into(&mut response.message);
                }
                Ok((_, found)) => {
                    let kept = draft.notes.trim_end();
                    draft.notes = if kept.is_empty() { found } else { format!("{kept}\n\n{found}") };
                    draft.round = draft.round.wrapping_add(1);
                }
                Err(problem) => response.message = problem.to_string(),
            },
            "publish" => match Self::question(&mut self.sender, place, draft) {
                Ok(asked) => response.confirm = Some(asked),
                Err(said) => response.message = said,
            },
            "send" => {
                let (answers, (top, forge)) = (self.shelf.clone(), place.clone());
                let token = query.item.as_deref().unwrap_or_default();
                self.sender.agree(&self.context, token, move |_| answers.outdated(&top, forge));
            }
            other => {
                if let Some(field) = other.strip_prefix("set:").or_else(|| other.strip_prefix("submit:")) {
                    draft.set(field, typed);
                }
            }
        }
    }

    fn act_one(&mut self, place: &Place, tag: &str, query: &Query, response: &mut Response) {
        let (top, forge) = place;
        let sheet = self.sheets.entry((place.clone(), tag.to_owned())).or_default();
        let action = query.action.as_deref().unwrap_or_default();
        if let Some(field) = action.strip_prefix("set:") {
            return one::typed(sheet, tag, field, query.input.as_deref().unwrap_or_default());
        }
        if action == "send" {
            let (answers, at, token) = (self.shelf.clone(), place.clone(), query.item.as_deref().unwrap_or_default());
            return self.sender.agree(&self.context, token, move |_| answers.outdated(&at.0, at.1));
        }
        let all = self.shelf.found(top, *forge).1.and_then(Result::ok).unwrap_or_default();
        let Some(shown) = all.iter().find(|one| one.tag == tag) else {
            return;
        };
        match one::act(shown, *forge, (sheet, query), response) {
            Some(Ok((change, texts))) => response.confirm = Some(self.sender.ask((top, *forge), change, texts)),
            Some(Err(said)) => response.message = said,
            None => {}
        }
    }

    /// 送完了：發成功就收掉草稿，換成看剛發的那一個
    fn settle(&mut self) -> String {
        let Some(done) = self.sender.take() else {
            return String::new();
        };
        if let Some(problem) = done.problem {
            return problem;
        }
        let Some((place, view)) = self.reading.as_mut().filter(|(place, _)| place.0 == done.directory) else {
            return String::new();
        };
        match done.sent {
            Some(Change::Release { tag, .. }) => {
                self.drafts.remove(place);
                *view = View::One(tag);
            }
            Some(Change::OnRelease { tag, act, .. }) => match act {
                Onto::Delete => {
                    self.sheets.remove(&(place.clone(), tag.clone()));
                    if *view == View::One(tag) {
                        *view = View::Gone;
                    }
                }
                Onto::Edit { edit, .. } if edit.describe => drop(self.sheets.remove(&(place.clone(), tag))),
                Onto::Edit { .. } | Onto::Publish { .. } | Onto::Upload { .. } => {}
            },
            _ => {}
        }
        String::new()
    }

    fn show(&mut self, (place, view): &(Place, View), response: &mut Response) {
        let (top, forge) = place;
        self.shelf.look(top, *forge, false);
        let (loading, found) = self.shelf.found(top, *forge);
        let busy = self.sender.busy();
        response.pending = loading || busy.is_some();
        match (view, found) {
            (View::New, _) => self.drafts.entry(place.clone()).or_default().form(*forge, response),
            (View::One(tag), Some(Ok(all))) => match all.iter().find(|one| one.tag == *tag) {
                Some(one) => {
                    let sheet = self.sheets.entry((place.clone(), tag.clone())).or_default();
                    one::show(one, *forge, (sheet, busy.is_some()), response);
                }
                None if loading => {}
                None => response.lines.push(trf!("There is no release {tag}", tag)),
            },
            (View::One(_), Some(Err(problem))) => response.lines.push(problem),
            (View::One(_), None) | (View::Gone, _) => {}
        }
        response.lines.extend(busy.map(str::to_owned));
        response.lines.extend(self.sender.said(top));
        if loading && response.rows.is_empty() && *view != View::Gone {
            response.lines.push(tr("Loading…").to_owned());
        }
    }
}

#[cfg(test)]
impl Page {
    /// 確認框開著的那一份
    pub(super) fn asked(&self) -> Option<&Change> {
        self.sender.asked()
    }

    /// 當作送成了
    pub(super) fn finish(&mut self, directory: PathBuf, sent: Change) {
        self.sender.finish(Done { directory, sent: Some(sent), ..Done::default() });
    }
}

impl Plugin for Page {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        let place = place(&self.context, query)?;
        self.sender.follow(&place.0, query);
        let mut response = Response::default();
        let action = query.action.as_deref().unwrap_or_default();
        if let Some(tag) = action.strip_prefix(SHOW) {
            self.reading = Some((place, View::One(tag.to_owned())));
        } else if let Some(tag) = action.strip_prefix(NEW) {
            self.write(place, tag);
        } else if let Some((here, view)) = self.reading.clone() {
            if action == "refresh" {
                self.shelf.look(&here.0, here.1, true);
            }
            match view {
                View::One(tag) => self.act_one(&here, &tag, query, &mut response),
                View::Gone => {}
                View::New => self.act_new(&here, query, &mut response),
            }
        }
        let problem = self.settle();
        if !problem.is_empty() {
            response.message = problem;
        }
        if let Some(reading) = self.reading.clone() {
            self.show(&reading, &mut response);
        }
        response.corner = vec![Action::new("refresh", tr("Refresh")).icon("refresh")];
        Ok(response)
    }
}
