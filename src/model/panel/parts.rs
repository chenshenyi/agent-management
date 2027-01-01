//! 命令裡指名的部分：側欄的資訊、清單的列法、分頁的區塊、表格的看法。

use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};

use am_core::locale::tr;
use am_table::{PAGE, View};

/// 側欄卡片上可以開關的資訊
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum DisplayItem {
    Branch,
    Agent,
    Mr,
}

/// 搜尋結果與改動清單怎麼列
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum ListStyle {
    #[default]
    List,
    Tree,
}

/// 對開著的文字檔做什麼
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum EditAction {
    Start,
    #[value(help = tr("Write the changes to the file"))]
    Save,
    #[value(help = tr("Stop editing and drop what was not saved"))]
    Discard,
    #[value(help = tr("Find text in the file being edited or the log shown; the same text again goes to the next match"))]
    Find,
}

/// 表格的哪些列、怎麼排
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Args)]
pub struct RowView {
    /// Only rows that contain this text
    #[arg(long, default_value = "", hide_default_value = true, value_name = tr("TEXT"))]
    pub find: String,
    /// Sort by this column
    #[arg(long, value_name = tr("COLUMN"))]
    pub sort: Option<String>,
    /// Sort from large to small
    #[arg(long, requires = "sort")]
    pub desc: bool,
    /// Page, 200 rows each
    #[arg(long, default_value_t = 1)]
    pub page: usize,
}

impl From<RowView> for View {
    fn from(rows: RowView) -> Self {
        let offset = rows.page.saturating_sub(1).saturating_mul(PAGE);
        Self { find: rows.find, sort: rows.sort, descending: rows.desc, offset, limit: PAGE }
    }
}

/// 開著的表格要看哪裡
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Args)]
pub struct TableView {
    /// Database: the table to show; the current one when omitted
    #[arg(long, value_name = tr("TABLE"))]
    pub name: Option<String>,
    #[command(flatten)]
    #[serde(flatten)]
    pub rows: RowView,
}
