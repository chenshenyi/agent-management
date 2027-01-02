//! plugin 與本程式之間的介面。plugin 只交出資料（狀態列的一格、卡片上的字、分頁的列、可以按的動作），
//! 畫面由本程式畫；內建的與市集安裝的實作同一個 [`Plugin`]。

mod graph;
pub mod thread;

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thread::Thread;

/// 本程式問 plugin 的事
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    Statusbar,
    Card,
    Tab,
    Action,
    /// 側欄篩選：哪些 repo 與 worktree 符合
    Filter,
    /// 命令列的子命令（協定 6）
    Command,
    /// 一個引用現在的內容（協定 6）
    Refer,
    /// 網頁工具列上的按鈕（協定 6）
    Web,
}

impl Method {
    /// 外部 plugin 的協定裡寫的名稱
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Statusbar => "statusbar",
            Self::Card => "card",
            Self::Tab => "tab",
            Self::Action => "action",
            Self::Filter => "filter",
            Self::Command => "command",
            Self::Refer => "refer",
            Self::Web => "web",
        }
    }
}

/// 一次請求除了問什麼之外要帶的東西
#[derive(Debug, Default, Clone)]
pub struct Query {
    pub action: Option<String>,
    pub targets: Vec<Target>,
    /// 分頁：目前看的資料夾、輸入框的字、點的那一列
    pub directory: Option<PathBuf>,
    pub input: Option<String>,
    pub item: Option<String>,
    /// 分頁：目前選到的 session（沒選 session 是 `None`）
    pub session: Option<String>,
    /// 分頁：拖放時落在哪一列（列的代號；空字串是根目錄）
    pub target: Option<String>,
    /// 子命令：命令名稱與它後面的參數
    pub args: Vec<String>,
}

/// 引用的東西現在的樣子；主程式寫成給 agent 的文字
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Referenced {
    /// 標籤上的名稱
    pub label: String,
    /// 主程式認得的圖示名稱
    pub icon: String,
    /// 逐行寫出的（名稱、值）
    pub facts: Vec<(String, String)>,
    /// 要改它時用的命令，每個第一個字是這個 extension 自己的子命令
    pub commands: Vec<Vec<String>>,
}

/// 請主程式打開一個網址
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Browse {
    pub address: String,
    /// 用預設的瀏覽器，不用內建的網頁
    pub external: bool,
}

pub trait Plugin: Send {
    /// 隔多久問一次狀態列與卡片；只有分頁的用不到
    fn interval(&self) -> Duration {
        Duration::from_secs(60)
    }

    /// 在背景執行緒呼叫，可以慢
    ///
    /// # Errors
    ///
    /// 做不到時的原因，顯示給使用者。
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String>;
}

/// 側欄上的一個 repo 或 worktree
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    pub path: String,
    pub branch: String,
}

/// plugin 的回答（外部 plugin 是 stdout 一個 JSON）；每種請求用得到的欄位不同
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Response {
    pub text: String,
    /// 狀態列那一格標成作用中
    pub active: bool,
    pub lines: Vec<String>,
    pub actions: Vec<Action>,
    pub message: String,
    pub chips: Vec<Chip>,
    /// 分頁：輸入框的提示字（沒有是不顯示輸入框）與各列
    pub placeholder: String,
    pub rows: Vec<TabRow>,
    /// 分頁：第二串列，和 `rows` 之間有一條可以拖的分隔線（各自捲動）；沒有就只有 `rows`
    pub lower: Vec<TabRow>,
    /// 上面那串佔多少百分比（20～80）；沒給用 50。拖完分隔線時送 `split:<百分比>`
    pub split: u8,
    /// 分頁：標題列右邊的幾個字（例如有幾項）與它的語意色
    pub summary: String,
    pub summary_tone: String,
    /// 分頁：輸入框下面的篩選標籤（`Action::section` 相同的一行，`checked` 是開著的），
    /// 與 `lines` 那一行右邊的文字按鈕（放不下時在它下面一行）
    pub filters: Vec<Action>,
    pub footer: Vec<Action>,
    /// 分頁：輸入框上面的一排開關（`checked`；有 `icon` 的畫成圖示按鈕）；按了送 `<id>`
    pub toggles: Vec<Action>,
    /// 分頁：標題列右邊的圖示按鈕
    pub corner: Vec<Action>,
    /// 分頁：不常用的動作，收在一顆「⋯」裡（`disabled` 的不列），在標題列最右邊
    pub more: Vec<Action>,
    /// 分頁：主輸入框之外的欄位（取代成、只找哪些檔案…）；打字送 `set:<id>`＋`input`，Enter 送 `submit:<id>`
    pub fields: Vec<Field>,
    /// 請主程式打開網址（協定 5，權限 `open:url`）；只有使用者剛做的動作的回答才照做
    pub browse: Option<Browse>,
    /// 請主程式把這段字放到剪貼簿（協定 5，權限 `clipboard`）；同上
    pub copy: Option<String>,
    /// 子命令與網頁按鈕：做不到的原因（命令列以失敗結束）
    pub error: String,
    /// 子命令：`--json` 要印的東西
    pub output: Option<Value>,
    /// 引用：現在的內容
    pub referenced: Option<Referenced>,
    /// 請主程式問使用者要不要做；同意就送 `action`（帶 `item`），不同意什麼都不送
    pub confirm: Option<Confirm>,
    /// 還沒做完（例如搜尋進行中）：主程式稍後會自己再問一次
    pub pending: bool,
    /// 磁碟上的檔案被這次動作改了：中間欄正在看的檔案重讀
    pub reload: bool,
    /// 欄位下面並排的按鈕，第一個是主要的（`disabled` 的畫成灰的）；按了送 `<id>`
    pub commands: Vec<Action>,
    /// `commands` 下面的欄位，用法同 `fields`
    pub below: Vec<Field>,
    /// 請主程式問使用者一個名稱（新增、改名）；填好送 `action`＋`item`＋`input`
    pub prompt: Option<Prompt>,
    /// 請主程式讓使用者選檔案，可以好幾個；選了送 `action`＋`item`＋`input`（完整路徑的 JSON 陣列），`value` 用不到。
    /// 只有內建的分頁用得到
    #[serde(skip)]
    pub files: Option<Prompt>,
    /// 請主程式讓使用者從清單挑一個；挑了送 `action`＋`item`＋`input`（挑的 `id`）
    pub choose: Option<Choose>,
    /// 列表空白處的右鍵選單
    pub menu: Vec<Action>,
    /// 檔案被改名或刪掉：中間欄正在看的檔案跟過去（`to` 空的是刪掉）
    pub moved: Vec<Moved>,
    /// 篩選：符合的路徑（要求裡的 `targets` 的子集）
    pub matches: Vec<String>,
    /// 請主程式在中間欄打開檔案（分頁的資料夾裡的）
    pub open: Option<Open>,
    /// 請主程式在中間欄看分頁那個資料夾（repo）裡的一個 commit，或其中一個檔案的改動
    pub show: Option<Show>,
    /// 請主程式換到另一個內建分頁並對它做一個動作；只有內建的分頁用得到，外部 plugin 給的不讀
    #[serde(skip)]
    pub jump: Option<Jump>,
    /// 請主程式在中間欄打開另一個內建功能交的一頁，並對它做一個動作；只有內建的分頁用得到
    #[serde(skip)]
    pub page: Option<Jump>,
    /// `page` 看的是這個資料夾的：先在側欄選到它；空的是現在選的。只有內建的分頁用得到
    #[serde(skip)]
    pub place: Option<PathBuf>,
    /// 請主程式在中間欄看 MR 上的一串留言；只有內建的分頁用得到
    #[serde(skip)]
    pub thread: Option<Thread>,
    /// 請主程式在中間欄打開分頁的資料夾以外的檔案；只有內建的分頁用得到
    #[serde(skip)]
    pub file: Option<OpenFile>,
    /// 請主程式在中間欄看一個 CI 工作的 log；只有內建的分頁用得到
    #[serde(skip)]
    pub log: Option<JobLog>,
}

/// 完整路徑的檔案；`edit` 是直接開始改
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenFile {
    pub path: PathBuf,
    pub edit: bool,
}

/// 哪個 repo 的哪個工作；`gitlab` 是假的就是 GitHub
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobLog {
    pub repository: PathBuf,
    pub gitlab: bool,
    pub job: u64,
}

/// 換到哪個分頁、對它做什麼
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Jump {
    pub tab: String,
    pub action: String,
}

/// 正在看的是哪個 MR 的哪一版
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Version {
    /// `github.com/owner/repo#7`
    pub request: String,
    /// MR 分支那時最新的 commit
    pub head: String,
    /// 它從要合併進的分支分出來的地方
    pub start: String,
    /// 整個 MR 的改動合成的 commit；只在本機
    pub commit: String,
}

impl Version {
    /// `#7`
    #[must_use]
    pub fn reference(&self) -> &str {
        self.request.rfind(['#', '!']).and_then(|at| self.request.get(at..)).unwrap_or_default()
    }
}

pub use graph::{Graph, GraphHalf, GraphLabel, GraphLine};

/// 分頁的一列
#[expect(clippy::struct_excessive_bools, reason = "一個可選的外觀一個欄位，是 plugin 協定的一部分")]
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct TabRow {
    pub id: String,
    pub text: String,
    /// 名稱後面的次要字：平行列出的檔案所在的資料夾。放不下時先省略它的前面
    pub folder: String,
    /// 右邊的小字
    pub detail: String,
    /// 小字的語意色（同 `tone`）；空的是淡色
    pub detail_tone: String,
    pub depth: u32,
    /// 有值就在最前面畫勾選框（值是勾了沒有）；點它送出 `toggle` 動作
    pub checked: Option<bool>,
    /// 勾選框後面的小圖示：`question`、`eye`、`spinner`，檔案樹的 `folder`、`file` 與 `file-<類別>`（`am_explorer::kind`）；
    /// 認不得的畫成轉圈的圖示，空的不畫
    pub icon: String,
    /// 圖示轉圈（進行中）
    pub spin: bool,
    /// 圖示與文字的語意色：`success`、`accent`、`danger`、`warning`、`muted`；空的是一般
    pub tone: String,
    /// 右鍵選單
    pub menu: Vec<Action>,
    /// 有內容就畫成這些片段（各自有樣式）而不是 `text`；`text` 仍是無障礙標籤
    pub segments: Vec<Segment>,
    /// 最前面的展開箭頭（有值才畫；值是展開了沒有；資料夾與檔案的列不畫，資料夾改用圖示的開合表示）。點這一列送出的就是切換，由 plugin 記
    pub expanded: Option<bool>,
    /// 樹狀裡沒有箭頭的列：空出箭頭那一格，跟同一層有箭頭的對齊；資料夾與檔案的列不用
    pub leaf: bool,
    /// 有值就是線圖裡的一列：左邊畫線，字只佔一行。只有內建的分頁用，外部 plugin 給的不讀
    #[serde(skip)]
    pub graph: Option<Graph>,
    /// 正在看的那一列（畫選取底色）
    pub selected: bool,
    /// 粗體
    pub strong: bool,
    /// 列尾的小按鈕（`icon`、`title` 是說明）；按了送 `<id>`＋`item`
    pub buttons: Vec<Action>,
    /// 可以拖：拖到別列放開送 `move`＋`item`（被拖的）＋`target`（落在的列）；每一列都是放開的目標
    pub drag: bool,
    /// 畫成一張卡片而不是一列：`text` 是標題，`detail` 是右上角的小字，`buttons` 畫成文字按鈕（`checked` 是主要的），
    /// `tone` 是狀態那一行的顏色。下面幾個欄位只有卡片用
    pub card: bool,
    /// 整張卡片按得下去，等於點這一列；沒有箭頭也沒有 `more` 的卡片用。同 `images`，只有內建的分頁能給
    #[serde(skip)]
    pub pick: bool,
    /// 卡片內容下面的圖（完整路徑），點第幾張送 `image:<從 0 起>`。只有內建的分頁能給，外部 plugin 給的不讀
    #[serde(skip)]
    pub images: Vec<String>,
    /// 卡片上自己一列的按鈕（在圖下面），跟決定用的按鈕分開。同 `images`，只有內建的分頁能給
    #[serde(skip)]
    pub aside: Vec<Action>,
    /// 卡片上可以勾的選項，一個一列（`switch` 是只能選一個的，畫成圓的）；按了送 `<id>`。同 `images`，只有內建的分頁能給
    #[serde(skip)]
    pub choices: Vec<Action>,
    /// 卡片上的輸入框，打字送 `set:<id>`。同 `images`，只有內建的分頁能給
    #[serde(skip)]
    pub field: Option<Field>,
    /// 左上角的分類
    pub label: String,
    /// 標題下面的細節
    pub meta: String,
    /// 內容預覽（純文字，可以多行）；太長由 plugin 截短，`more` 是展開、收起的連結文字，按了等於點這一列
    pub body: String,
    pub more: String,
    /// 內容下面的狀態或結果
    pub status: String,
    /// 這一列是什麼，`<種類>:<代號>`：可以拖進對話當引用。不認得的種類忽略
    pub refer: String,
}

impl TabRow {
    /// 縮在別的列底下的一行說明
    #[must_use]
    pub fn note(text: impl Into<String>) -> Self {
        Self { text: text.into(), tone: "muted".to_owned(), depth: 1, ..Self::default() }
    }
}

/// 一列裡的一段字；樣式：空的是一般，`muted` 淡色，`match` 命中，`removed`、`added` 取代預覽的前後
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Segment {
    pub text: String,
    pub style: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
#[expect(clippy::struct_excessive_bools, reason = "各自獨立的開關，欄位名就是線上格式")]
pub struct Field {
    pub id: String,
    pub placeholder: String,
    /// plugin 記的目前內容（只在第一次打開分頁時放進輸入框，之後輸入框以使用者打的為準）
    pub value: String,
    /// 多行的輸入框
    pub multiline: bool,
    /// 多行時高一點，給長內容用
    pub tall: bool,
    /// 說明在左邊、只放得下幾個字的小框，兩邊是 `inner` 的兩顆按鈕；Enter 或離開時送 `submit:<id>`，打字不送。
    /// 只有內建的分頁用，外部 plugin 給的不讀
    #[serde(skip)]
    pub narrow: bool,
    /// 這一次的 `value` 要真的換掉輸入框裡的字（例如 AI 產生的訊息、commit 之後清空）
    pub replace: bool,
    /// 單行輸入框裡面靠右的圖示開關
    pub inner: Vec<Action>,
    /// 單行輸入框後面的文字按鈕
    pub buttons: Vec<Action>,
    /// 有值就畫成勾選框（值是勾了沒有），`placeholder` 是旁邊的字；按了送 `<id>`
    pub checked: Option<bool>,
    /// 不是輸入框，只是一段說明（`placeholder`）
    pub note: bool,
    /// 並排的幾個小輸入框，`placeholder` 是各自上面的標題；打字送 `set:<那一個的 id>`
    pub columns: Vec<Self>,
}

impl Field {
    /// 單行輸入框
    #[must_use]
    pub fn text(id: &str, placeholder: &str, value: &str) -> Self {
        Self { id: id.to_owned(), placeholder: placeholder.to_owned(), value: value.to_owned(), ..Self::default() }
    }
}

/// 請使用者從清單挑一個
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Choose {
    pub title: String,
    pub options: Vec<Choice>,
    /// 選項由主程式填：側欄裡的資料夾、repo 與 worktree，扣掉值寫的那一個（協定 5）
    pub folders: Option<String>,
    pub action: String,
    pub item: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Choice {
    pub id: String,
    pub text: String,
    /// 下面的小字，搜尋時也看
    pub detail: String,
    pub depth: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Confirm {
    /// 對話框標題與按鈕上的字；空的用預設（取代）
    pub title: String,
    pub text: String,
    /// 紅字警告，空的不顯示
    pub warning: String,
    pub label: String,
    pub action: String,
    pub item: String,
    /// 按下去不會拿掉或蓋掉東西：按鈕用主要的顏色，不用紅的
    pub safe: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Prompt {
    pub title: String,
    /// 一開始填的字
    pub value: String,
    pub action: String,
    pub item: String,
}

/// 一個檔案或資料夾換了路徑（相對分頁的資料夾）
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Moved {
    pub from: String,
    /// 空的是刪掉了
    pub to: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Show {
    pub commit: String,
    /// 有路徑是那個檔案在這個 commit 的改動，空的是整個 commit
    #[serde(default)]
    pub path: String,
    /// 看工作目錄的改動（`path` 相對 repo 根目錄，`commit` 空的）而不是 commit；`staged` 是看已暫存的那一份
    #[serde(default)]
    pub diff: bool,
    #[serde(default)]
    pub staged: bool,
    /// `commit` 是這個 MR 合成的；只有內建的分頁用得到
    #[serde(skip)]
    pub version: Option<Version>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Open {
    /// 相對分頁的資料夾
    pub path: String,
    #[serde(default)]
    pub line: u32,
}

#[expect(clippy::struct_excessive_bools, reason = "四個各自獨立的旗標，任何組合都成立，不是一個狀態")]
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Action {
    pub id: String,
    pub title: String,
    /// 目前選中的那一項
    #[serde(default)]
    pub checked: bool,
    /// 篩選標籤的分組，同一組一行；其他地方不用
    #[serde(default)]
    pub section: String,
    /// 圖示名稱（`replace`、`list`、`tree`…，主程式認得的）；空的畫文字
    #[serde(default)]
    pub icon: String,
    /// 按不下去
    #[serde(default)]
    pub disabled: bool,
    /// 列尾的按鈕畫成寫著 `title` 的開關（`checked` 是開著）。只有內建的分頁用，外部 plugin 給的不讀
    #[serde(skip)]
    pub switch: bool,
    /// 篩選收在標籤旁的漏斗選單裡（`section` 是分組標題）；選單的清除鈕送 `filter:clear`。
    /// 只有內建的分頁用，外部 plugin 給的不讀
    #[serde(skip)]
    pub tucked: bool,
}

impl Action {
    #[must_use]
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self { id: id.into(), title: title.into(), ..Self::default() }
    }

    /// 畫成圖示，`title` 是滑過時的說明
    #[must_use]
    pub fn icon(self, name: &str) -> Self {
        Self { icon: name.to_owned(), ..self }
    }

    #[must_use]
    pub fn checked(self, on: bool) -> Self {
        Self { checked: on, ..self }
    }

    #[must_use]
    pub fn disabled(self, off: bool) -> Self {
        Self { disabled: off, ..self }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Chip {
    pub path: String,
    pub text: String,
    /// 語意色：`success`、`accent`、`danger`、`warning`、`muted`；空的是一般的小字
    #[serde(default)]
    pub tone: String,
}

#[cfg(test)]
mod tests {
    use super::Method;

    /// 裝好的外部 plugin 靠這些字認得請求
    #[test]
    fn method_names_are_part_of_the_protocol() {
        let names = [Method::Statusbar, Method::Card, Method::Tab, Method::Action, Method::Filter].map(Method::name);
        assert_eq!(names, ["statusbar", "card", "tab", "action", "filter"]);
    }
}

#[cfg(test)]
mod properties {
    use proptest::prelude::*;

    use super::Response;

    proptest! {
        // plugin 回來的是任意位元組：讀不懂就是錯誤，不能 panic
        #[test]
        fn a_plugins_answer_is_untrusted_input(text in "(?s).{0,400}") {
            drop(serde_json::from_str::<Response>(&text));
        }

        #[test]
        fn a_response_survives_the_wire(text in "(?s).{0,60}", message in "(?s).{0,60}", active: bool) {
            let response = Response { text, active, message, ..Response::default() };
            let wire = serde_json::to_string(&response).unwrap();
            prop_assert_eq!(serde_json::from_str::<Response>(&wire).unwrap(), response);
        }
    }
}
