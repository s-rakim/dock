//! The last few things that happened, for the report in the settings window.
//! Kept in memory only.

use std::{
    collections::VecDeque,
    sync::{LazyLock, Mutex},
    time::Instant,
};

const KEPT: usize = 400;

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

pub fn add(line: String) {
    let at = START.elapsed().as_secs_f32();
    if let Ok(mut l) = LINES.lock() {
        if l.len() == KEPT {
            l.pop_front();
        }
        l.push_back(format!("{at:8.2}  {line}"));
    }
}

pub fn all() -> String {
    LINES.lock().map(|l| l.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\r\n")).unwrap_or_default()
}

#[macro_export]
macro_rules! note {
    ($($t:tt)*) => { $crate::log::add(format!($($t)*)) };
}
