//! issue 分頁：這個 repo 開啟中的 issue。

use super::{Lookup, listing};
use crate::actions::Context;
use am_core::locale::tr;
use am_forge::board::Entry;
use am_forge::listing::Kind;
use am_plugin::{Method, Plugin, Query, Response};

#[derive(Debug)]
pub struct Issues {
    context: Context,
    found: Lookup<Vec<Entry>>,
}

impl Issues {
    pub fn new(context: Context) -> Self {
        Self { context, found: Lookup::default() }
    }
}

impl Plugin for Issues {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        listing(&self.context, &self.found, (Kind::Issues, tr("Open issues"), "issue"), query)
    }
}
