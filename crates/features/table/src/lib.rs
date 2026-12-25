//! CSV 檔與 `SQLite` 資料庫讀成一頁一頁的表格，並改其中的格子與列。每個函式各自開檔、做完就關，不留狀態。

pub mod csv;
pub mod database;

use std::path::Path;

/// 一頁幾列
pub const PAGE: usize = 200;
/// 比這長的內容只給開頭，不能在表格裡改
const LONGEST: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Csv,
    Database,
}

/// CSV 照副檔名，資料庫照檔案開頭；都不是就是 `None`
#[must_use]
pub fn kind(path: &Path) -> Option<Kind> {
    if csv::is_csv(path) { Some(Kind::Csv) } else { database::is_database(path).then_some(Kind::Database) }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    Null,
    Number(String),
    Text(String),
    /// 太長，只有開頭
    Long(String),
    /// 二進位內容的長度
    Blob(usize),
}

impl Cell {
    fn text(value: &str) -> Self {
        if value.len() > LONGEST {
            Self::Long(value.get(..value.floor_char_boundary(LONGEST)).unwrap_or_default().to_owned())
        } else {
            Self::Text(value.to_owned())
        }
    }

    /// 可以在表格裡改
    #[must_use]
    pub const fn editable(&self) -> bool {
        matches!(self, Self::Null | Self::Number(_) | Self::Text(_))
    }

    /// 文字內容；NULL 與二進位沒有
    #[must_use]
    pub fn value(&self) -> Option<&str> {
        match self {
            Self::Number(text) | Self::Text(text) | Self::Long(text) => Some(text),
            Self::Null | Self::Blob(_) => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// 宣告的型別；CSV 沒有
    pub declared: String,
    /// 資料庫算出來的欄位不能改
    pub editable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// 改這一列時用的識別：CSV 是第幾列（從 1 起算，標題列不算），資料庫是主鍵的值；空的不能改
    pub key: String,
    pub cells: Vec<Cell>,
}

/// 怎麼看：找什麼、照哪一欄排、從第幾列開始
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    /// 任何一欄含這段字（不分大小寫）；空的不篩
    pub find: String,
    /// 欄位名稱
    pub sort: Option<String>,
    pub descending: bool,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grid {
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    /// 符合的一共幾列
    pub total: usize,
    pub offset: usize,
    /// 可以改格子、增減列
    pub editable: bool,
    /// 讀的當下的內容；CSV 改之前拿來比對有沒有被別人改過
    pub version: u64,
}
