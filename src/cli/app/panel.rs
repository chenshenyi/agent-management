//! 操作開著的視窗。

use std::fs;
use std::path::{Path, PathBuf};

use clap::builder::PossibleValuesParser;
use clap::{ArgGroup, Subcommand};

use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::plugins as installer;
use crate::actions::worktree::blame;
use crate::cli::work::forge::request;
use crate::model::panel::{
    Command, DisplayItem, EditAction, Fold, GitSection, HistoryScope, JumpTo, ListStyle, PaneSpot, Panel, Side, Tab,
    TabRow, TabSpot, TableView,
};
use crate::model::plugins;
use crate::model::settings::page_ids;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Subcommand)]
pub enum Ui {
    /// Select a folder, repo or worktree (path) or a session (id)
    Select { target: String },
    /// Clear the selection (like clicking the empty part of the sidebar)
    Deselect,
    /// Expand or collapse a folder, repo or worktree
    Toggle { path: PathBuf },
    /// Open the settings page
    Settings {
        /// Change the settings of this folder or repo (global when omitted)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Page to open; the id of a group (such as `agent`) means its first page
        #[arg(long, value_parser = PossibleValuesParser::new(page_ids()))]
        section: Option<String>,
        /// Open the page of an extension
        #[arg(long = "extension", visible_alias = "plugin", value_name = "EXTENSION")]
        plugin: Option<String>,
        /// Open a marketplace (on the marketplace page)
        #[arg(long, conflicts_with_all = ["plugin", "section", "dir"])]
        market: Option<String>,
    },
    /// Open the syntax highlighting page and scan which file types the folders contain
    ScanLanguages,
    /// Scan the folders again
    Rescan,
    /// Turn on the debugging picker: click anywhere in the window to mark it, see which elements are there and type the change you want (also Cmd+Option+D)
    Pick {
        /// Turn it off
        #[arg(long)]
        off: bool,
    },
    /// Show the whole message of the status bar (`--clear` dismisses it)
    Notice {
        #[arg(long)]
        clear: bool,
    },
    /// Close the window and open it again (for extensions that need a restart); unsent text is lost
    Restart,
    /// Open the usage page
    Usage,
    /// Open the list of everything waiting for you
    Waiting,
    /// Open the quick jump box; closes it when the same one is already open
    Jump { to: JumpTo },
    /// Set the sidebar filters (`repos`, `sessions`, `todo`, `todo:<type>`, `plugin:<name>`); none clears them
    Filter { keys: Vec<String> },
    /// Go to a turn of the current session's conversation; the latest when omitted
    Turn { page: Option<usize> },
    /// Show more of the earlier replies to the question on screen
    Earlier,
    /// Append text to the input box of the current session (“Send to chat” on a selection in the file view)
    Compose { text: String },
    /// Expand a sidebar
    Show { side: Side },
    /// Collapse a sidebar
    Hide { side: Side },
    /// Sidebar width (left 200–520, right 304–640)
    Width { side: Side, width: u16 },
    /// Switch the right sidebar to a tab
    Tab { tab: Tab },
    /// Switch the right sidebar to the tab of an external extension
    #[command(name = "extension-tab", alias = "plugin-tab")]
    PluginTab { name: String },
    /// Show a tab of the right sidebar in its row (`--hide` puts it in “⋯”); takes the name of a tab or of an external extension
    TabRow {
        name: String,
        #[arg(long)]
        hide: bool,
    },
    /// Move a tab of the right sidebar next to another one, or restore the default order; takes the same names as `tab-row`
    #[command(group(ArgGroup::new("change").required(true).args(["before", "after", "reset"])))]
    TabOrder {
        #[arg(required_unless_present = "reset", conflicts_with = "reset")]
        name: Option<String>,
        /// Put it before this tab
        #[arg(long, value_name = "TAB")]
        before: Option<String>,
        /// Put it after this tab
        #[arg(long, value_name = "TAB")]
        after: Option<String>,
        /// Restore the default layout: order, what is stacked, what is folded and the heights
        #[arg(long)]
        reset: bool,
    },
    /// Arrange one part of the right sidebar (the names of `tab`, or an external extension): stack it in a tab with others, fold it, give it more height
    #[command(group(ArgGroup::new("change").required(true).args(["above", "below", "with", "alone", "collapse", "expand", "share"])))]
    Pane {
        name: String,
        /// Stack it right above this part, in the tab where that one is
        #[arg(long, value_name = "PART")]
        above: Option<String>,
        /// Stack it right below this part
        #[arg(long, value_name = "PART")]
        below: Option<String>,
        /// Stack it at the bottom of the tab where this part is
        #[arg(long, value_name = "PART")]
        with: Option<String>,
        /// Move everything in its tab along with it
        #[arg(long, conflicts_with_all = ["alone", "collapse", "expand", "share"])]
        whole_tab: bool,
        /// Give it a tab of its own
        #[arg(long)]
        alone: bool,
        /// Show only its title
        #[arg(long)]
        collapse: bool,
        #[arg(long)]
        expand: bool,
        /// Share of the height among the expanded parts of its tab, in percent
        #[arg(long, value_name = "PERCENT", value_parser = clap::value_parser!(u8).range(1..=99))]
        share: Option<u8>,
    },
    /// Show a file in the middle column
    View {
        file: PathBuf,
        /// Scroll to this line and mark it
        #[arg(long, default_value_t = 0)]
        line: u32,
    },
    /// Show a commit in the middle column
    Commit {
        hash: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Open an issue in the middle column
    Issue {
        number: u64,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Open an MR in the middle column
    Mr {
        /// The MR (`12`, an address or a branch); the one of the current branch when omitted
        which: Option<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Search results as a flat list or a tree
    SearchView { view: ListStyle },
    /// Changes as a flat list or a tree
    ChangesView { view: ListStyle },
    /// List the files of a turn or an MR in the Changes tab one after another, or as a tree
    FilesView { view: ListStyle },
    /// Which commits the history of the Git tab lists
    History { scope: HistoryScope },
    /// Expand or collapse one of the three groups in the list of changes
    Section {
        section: GitSection,
        /// Collapse it (expands when omitted)
        #[arg(long)]
        collapse: bool,
    },
    /// Show all queued messages (`--collapse` shows one line)
    Queue {
        #[arg(long)]
        collapse: bool,
    },
    /// Show all of a long message you sent (`--collapse` shows the beginning)
    Message {
        #[arg(long)]
        collapse: bool,
    },
    /// Open the settings with the advanced part of “Background runs” showing (`--collapse` hides it)
    Advanced {
        #[arg(long)]
        collapse: bool,
    },
    /// List what the selected session has running in the background (`--collapse` shows one line)
    Tasks {
        #[arg(long)]
        collapse: bool,
    },
    /// Show a background task of the selected session in the middle column (`tasks <session>` lists their ids)
    Task { id: String },
    /// Open the context usage of the selected session
    Context,
    /// Show the list of line comments (`--collapse` shows one line)
    Comments {
        #[arg(long)]
        collapse: bool,
    },
    /// Choose what the open CSV file or database shows: table, search, sorting and page
    Table(TableView),
    /// Show the source of the open SVG, Markdown or CSV file (`--off` goes back to the image, the preview or the table)
    Source {
        #[arg(long)]
        off: bool,
    },
    /// Edit the text file open in the middle column
    Edit {
        #[arg(value_enum, default_value = "start")]
        action: EditAction,
        /// What to find (only with `find`)
        #[arg(value_name = tr("TEXT"))]
        text: Option<String>,
    },
    /// Wrap long lines in the middle column (`--off` turns it off and scrolls sideways)
    Wrap {
        #[arg(long)]
        off: bool,
    },
    /// Show one file at a time in a diff of several files (`--off` shows all files in a row)
    Single {
        #[arg(long)]
        off: bool,
    },
    /// Show the branch, agent status or MR on sidebar cards
    Display {
        item: DisplayItem,
        /// Hide it (shows it when omitted)
        #[arg(long)]
        hide: bool,
    },
    /// Show who last changed each line beside the open file (`--off` hides it)
    Blame {
        #[arg(long)]
        off: bool,
    },
    /// List the commits that touched a file in the Files tab; the path is relative to the repo root
    FileHistory {
        #[arg(required_unless_present = "off")]
        file: Option<String>,
        #[arg(long)]
        off: bool,
        /// A folder in the repo; the current one when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Show a diff in the middle column; the path is relative to the repo root
    Diff {
        file: String,
        #[arg(long)]
        staged: bool,
        /// A folder in the repo; the current one when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn canonical(path: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(path).map_err(|error| Problem::io(tr("open"), path, &error))
}

pub fn ui(context: &Context, action: Ui) -> Outcome {
    let command = command(context, action)?;
    for id in command.plugins() {
        installer::require(context, id)?;
    }
    Panel::new(&context.local.state()).send(&command)
}

/// 打開設定頁的命令；plugin 與市集要存在
fn settings(
    context: &Context,
    dir: Option<&Path>,
    section: Option<String>,
    plugin: Option<String>,
    market: Option<String>,
) -> Outcome<Command> {
    let installed = installer::by_name(context);
    if let Some(id) = plugin.as_deref().filter(|id| !plugins::exists(id) && !installed.contains_key(*id)) {
        return Err(Problem::Refused(trf!("No such extension: {id}", id)));
    }
    let directory = dir.map(canonical).transpose()?;
    if let Some(name) = market.as_deref()
        && !installer::marketplaces(context)?.iter().any(|one| one.name == name)
    {
        return Err(Problem::Refused(trf!("No marketplace {name}", name)));
    }
    let section = section.or_else(|| market.as_ref().map(|_| "market".to_owned()));
    Ok(Command::Settings { directory, section, plugin, market })
}

/// 沒說移哪個、移到哪裡的就是恢復預設
fn reorder(name: Option<String>, before: Option<String>, after: Option<String>) -> TabRow {
    let spot = before.map(TabSpot::Before).or_else(|| after.map(TabSpot::After));
    name.zip(spot).map_or(TabRow::Reset, |(name, spot)| TabRow::Move { name, spot })
}

fn file_history(file: &str, dir: Option<&Path>) -> Outcome<Command> {
    let here = Target::open(dir.unwrap_or_else(|| Path::new(".")))?;
    let top = here.repository()?;
    Ok(Command::FileHistory { directory: top.to_path_buf(), file: blame::locate_entry(top, Path::new(file))? })
}

/// 沒指定資料夾時是現在的位置
fn here(dir: Option<&Path>) -> Outcome<PathBuf> {
    canonical(dir.unwrap_or_else(|| Path::new(".")))
}

/// 一個功能疊到哪裡、展開收合或佔多高；都沒說就是自己一個分頁
fn pane(name: String, spot: Option<PaneSpot>, whole: bool, fold: Option<bool>, share: Option<u8>) -> TabRow {
    match (spot, share, fold) {
        (Some(spot), ..) => TabRow::Stack { name, spot, whole },
        (None, Some(percent), _) => TabRow::Share { name, percent },
        (None, None, Some(open)) => TabRow::Open { name, open },
        (None, None, None) => TabRow::Stack { name, spot: PaneSpot::Alone, whole },
    }
}

/// 路徑就用路徑，其他當成 session id
fn select(context: &Context, wanted: &str) -> Outcome<Command> {
    let target = match fs::canonicalize(wanted) {
        Ok(path) => path.display().to_string(),
        Err(_) => context.store.find(wanted)?.id,
    };
    Ok(Command::Select { target })
}

/// 送給視窗的命令：路徑與名稱在這裡先確認
fn command(context: &Context, action: Ui) -> Outcome<Command> {
    Ok(match action {
        Ui::Deselect => Command::Select { target: String::new() },
        Ui::Select { target } => select(context, &target)?,
        Ui::Toggle { path } => Command::Toggle { target: canonical(&path)? },
        Ui::Settings { dir, section, plugin, market } => settings(context, dir.as_deref(), section, plugin, market)?,
        Ui::ScanLanguages => Command::ScanLanguages,
        Ui::Rescan => Command::Rescan,
        Ui::Pick { off } => Command::Pick { on: !off },
        Ui::Notice { clear } => Command::Notice { open: !clear },
        Ui::Restart => Command::Restart,
        Ui::Usage => Command::Usage,
        Ui::Waiting => Command::Waiting,
        Ui::Jump { to } => Command::Jump { to },
        Ui::Filter { keys } => Command::Filter { keys },
        Ui::Turn { page } => Command::Turn { page },
        Ui::Earlier => Command::Earlier,
        Ui::Compose { text } => Command::Compose { text },
        Ui::Show { side } => Command::Sidebar { side, open: true },
        Ui::Hide { side } => Command::Sidebar { side, open: false },
        Ui::Width { side, width } => Command::Width { side, width },
        Ui::Tab { tab } => Command::Tab { tab },
        Ui::PluginTab { name } => Command::ExternalTab { name },
        Ui::TabRow { name, hide } => Command::TabRow(TabRow::Front { name, front: !hide }),
        Ui::TabOrder { name, before, after, .. } => Command::TabRow(reorder(name, before, after)),
        Ui::Pane { name, above, below, with, whole_tab, collapse, expand, share, .. } => {
            let beside = above.map(PaneSpot::Above).or_else(|| below.map(PaneSpot::Below));
            let spot = beside.or_else(|| with.map(PaneSpot::With));
            let fold = (collapse || expand).then_some(expand);
            Command::TabRow(pane(name, spot, whole_tab, fold, share))
        }
        Ui::View { file, line } => Command::View { path: canonical(&file)?, line },
        Ui::Commit { hash, dir } => Command::Commit { directory: here(dir.as_deref())?, hash },
        Ui::Issue { number, dir } => {
            Command::Issue { directory: Target::open(&here(dir.as_deref())?)?.repository()?.to_path_buf(), number }
        }
        Ui::Mr { which, dir } => request::locate(context, dir, which.as_deref())?,
        Ui::SearchView { view } => Command::SearchView { view },
        Ui::ChangesView { view } => Command::ChangesView { view },
        Ui::FilesView { view } => Command::FilesView { view },
        Ui::History { scope } => Command::History { scope },
        Ui::Section { section, collapse } => Command::Section { section, open: !collapse },
        Ui::Queue { collapse } => Command::Queue(Fold { open: !collapse }),
        Ui::Message { collapse } => Command::Message(Fold { open: !collapse }),
        Ui::Advanced { collapse } => Command::Advanced(Fold { open: !collapse }),
        Ui::Tasks { collapse } => Command::Tasks(Fold { open: !collapse }),
        Ui::Task { id } => Command::Task { id },
        Ui::Context => Command::Context,
        Ui::Comments { collapse } => Command::Comments(Fold { open: !collapse }),
        Ui::Table(view) => Command::Table(view),
        Ui::Source { off } => Command::Source { on: !off },
        Ui::Edit { action, text } => Command::Edit { step: action, text },
        Ui::Wrap { off } => Command::Wrap { on: !off },
        Ui::Single { off } => Command::Single { on: !off },
        Ui::Display { item, hide } => Command::Display { item, show: !hide },
        Ui::Blame { off } => Command::Blame { on: !off },
        Ui::FileHistory { file, off: false, dir } => file_history(&file.unwrap_or_default(), dir.as_deref())?,
        // 空的檔名是回到檔案樹
        Ui::FileHistory { off: true, .. } => Command::FileHistory { directory: PathBuf::new(), file: String::new() },
        Ui::Diff { file, staged, dir } => Command::Diff { directory: here(dir.as_deref())?, file, staged },
    })
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{TabRow, TabSpot, Ui, reorder};

    #[derive(Debug, Parser)]
    struct Line {
        #[command(subcommand)]
        action: Ui,
    }

    #[test]
    fn a_tab_is_moved_beside_another_or_all_are_restored() {
        let parsed = |arguments: &str| {
            let line =
                Line::try_parse_from(["ui", "tab-order"].into_iter().chain(arguments.split_whitespace())).ok()?;
            let Ui::TabOrder { name, before, after, .. } = line.action else {
                return None;
            };
            Some(reorder(name, before, after))
        };
        let moved = |spot| Some(TabRow::Move { name: "todo".to_owned(), spot });
        let cases = [
            ("todo --before git", moved(TabSpot::Before("git".to_owned()))),
            ("todo --after notes", moved(TabSpot::After("notes".to_owned()))),
            ("--reset", Some(TabRow::Reset)),
            // 不完整或互相矛盾的不收，不會變成恢復預設
            ("", None),
            ("todo", None),
            ("--before git", None),
            ("todo --reset", None),
            ("todo --before git --after files", None),
        ];
        for (arguments, expected) in cases {
            assert_eq!(parsed(arguments), expected, "{arguments}");
        }
    }
}
