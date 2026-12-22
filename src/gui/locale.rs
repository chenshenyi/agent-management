//! 把語系接到畫面：`.slint` 的 `@tr(…)` 執行時到現在的語系檔找翻譯。

use std::borrow::Cow;
use std::cell::RefCell;
use std::fs;
use std::time::SystemTime;

use am_core::locale::lookup;
use i_slint_core::context::with_existing_context;
use slint::PlatformError;
use slint_tr::Translator;

use super::Gui;
use crate::actions::locale;
use crate::actions::plugins::changed_marker;
use crate::system::config::Plugins;

struct Active;

impl Translator for Active {
    fn translate<'a>(&'a self, string: &'a str, context: Option<&'a str>) -> Cow<'a, str> {
        lookup(context.unwrap_or_default(), string).unwrap_or(string).into()
    }

    fn ntranslate<'a>(&'a self, n: u64, singular: &'a str, plural: &'a str, context: Option<&'a str>) -> Cow<'a, str> {
        let source = if n == 1 { singular } else { plural };
        lookup(context.unwrap_or_default(), plural).unwrap_or(source).into()
    }
}

/// 建好視窗之後裝一次；裝上時已經在畫面上的字會重算
pub fn install() -> Result<(), PlatformError> {
    with_existing_context(|context| context.set_external_translator(Some(Box::new(Active))))
}

/// 語系換了：全部 `@tr` 重算
pub fn update() {
    slint::update_all_translations();
}

/// 決定畫面上是什麼語言的東西；一樣就不必重讀語系檔（每次選取都會問一次）
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    language: String,
    plugins: Plugins,
    changed: Option<SystemTime>,
}

#[derive(Debug, Default)]
pub struct Applied(RefCell<Option<Stamp>>);

/// 照設定換 App 與各 plugin 的語言。回傳畫面上的字要不要重填
pub fn refresh(gui: &Gui) -> bool {
    let context = gui.context.borrow();
    let modified = fs::metadata(changed_marker(&context)).and_then(|one| one.modified());
    let now = Stamp {
        language: context.config.appearance.language.clone(),
        plugins: context.config.plugins.clone(),
        changed: modified.ok(),
    };
    let before = gui.locale.0.replace(Some(now.clone()));
    if before.as_ref() == Some(&now) {
        return false;
    }
    let changed = locale::activate(&context);
    if changed {
        update();
    }
    // 開視窗時語系已經套好（`main`），畫面也還沒有字
    before.is_some_and(|before| changed || before.plugins.locales != now.plugins.locales)
}
