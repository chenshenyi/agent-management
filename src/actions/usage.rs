//! token 用量的彙總；視窗與命令列都呼叫這裡。

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::Context;
use crate::model::session::claude;
use crate::model::usage::{Report, Scanner};

pub fn report(context: &Context, scanner: &mut Scanner, days: u16) -> Report {
    scanner.scan(&claude::config_directory(&context.local.home));
    scanner.report(Timestamp::now().to_zoned_datetime(TimeZone::system()).date(), days)
}
