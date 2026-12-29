//! 每個套件都用得到的：錯誤型別、XDG 位置、外部指令、語系，檔案鎖、共用的 JSON 檔與終端機輸出的文字，用代號找一項，時間離現在多久。

pub mod file;
pub mod id;
pub mod locale;
pub mod lock;
pub mod paths;
pub mod problem;
pub mod process;
pub mod terminal;
pub mod time;
