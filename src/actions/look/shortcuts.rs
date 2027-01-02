//! 改快捷鍵：視窗的「快捷鍵」頁與命令列的 `shortcuts` 都走這裡，寫進全域設定。

use crate::actions::Context;
use crate::actions::config::change_global;
use crate::model::shortcuts::bindings;
use crate::model::shortcuts::key::Key;
use crate::system::config::Config;
use am_core::problem::{Outcome, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    Key(Key),
    /// 不用快捷鍵
    Nothing,
    Default,
}

/// 被別的動作用著就不改。跟最新的設定檔比，別的行程剛改的也算
pub fn change(context: &Context, id: &str, to: To) -> Outcome {
    change_global(context, |text| {
        let config = Config::parse(text).map_err(Problem::Refused)?;
        let changed = match to {
            To::Key(key) => bindings::assign(&config, id, Some(key)),
            To::Nothing => bindings::assign(&config, id, None),
            To::Default => bindings::reset(&config, id),
        };
        changed.map(|one| vec![one]).map_err(Problem::Refused)
    })
}

pub fn reset_all(context: &Context) -> Outcome {
    change_global(context, |text| Ok(bindings::reset_all(&Config::parse(text).map_err(Problem::Refused)?)))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{To, change, reset_all};
    use crate::actions::Context;
    use crate::model::shortcuts::bindings::Bindings;
    use crate::model::shortcuts::key::command;
    use crate::system::config::Config;

    #[test]
    fn a_change_is_written_checked_and_taken_back() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let label = |id: &str| {
            let text = fs::read_to_string(context.local.config_file()).unwrap_or_default();
            Bindings::of(&Config::parse(&text).unwrap().shortcuts).label(id)
        };
        change(&context, "new-session", To::Key(command('n'))).unwrap();
        assert_eq!(label("new-session"), "Cmd+N");
        let taken = change(&context, "new-terminal", To::Key(command('n'))).unwrap_err().to_string();
        assert!(taken.contains("New session"), "{taken}");
        change(&context, "quit", To::Nothing).unwrap();
        assert_eq!(label("quit"), "");
        change(&context, "quit", To::Default).unwrap();
        assert_eq!((label("quit").as_str(), label("new-session").as_str()), ("Cmd+Q", "Cmd+N"));
        reset_all(&context).unwrap();
        assert_eq!(label("new-session"), "");
    }
}
