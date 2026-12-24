//! Keeping up to date from the project's releases on GitHub.

use crate::{
    config, net, note,
    release::{self, Release},
};
use std::{fs, path::PathBuf};

pub fn current() -> release::Version {
    release::version(env!("CARGO_PKG_VERSION")).unwrap_or_default()
}

/// The latest release if it is newer than `than`. `Err` if there was no asking.
pub fn look(than: release::Version) -> Result<Option<Release>, ()> {
    let answer = net::get(release::HOST, release::PATH).ok_or(())?;
    let latest = release::parse(&answer, cfg!(target_arch = "aarch64")).ok_or(())?;
    note!("latest release is {}, this is {}", release::show(latest.version), release::show(than));
    Ok((latest.version > than).then_some(latest))
}

/// Downloads a release, checks it is what GitHub says it should be, and leaves
/// it where `pending` finds it.
pub fn fetch(r: &Release) -> Option<PathBuf> {
    let to = config::update();
    if fs::read(&to).is_ok_and(|d| release::is_genuine(&d, r)) {
        return Some(to);
    }
    let data = net::download(&r.url, r.size)?;
    if !release::is_genuine(&data, r) {
        note!("the download of {} is not what it should be", release::show(r.version));
        return None;
    }
    fs::create_dir_all(to.parent()?).ok()?;
    let half = to.with_extension("part");
    fs::write(&half, data).ok()?;
    config::replace(&half, &to).ok()?;
    note!("fetched {}", release::show(r.version));
    Some(to)
}
