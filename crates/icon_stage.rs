// Shared by the `docs` and `console` build scripts via `include!`.
//
// Both crates stage the Lucide set into one cache file, and Cargo runs those
// scripts together. `fs::write` truncates before it writes, so one script can
// read an empty file. Topcoat then treats that empty file as a finished cache.

use std::fs::File;
use std::io::{self, ErrorKind};
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;

#[allow(clippy::panic)]
fn stage_icons() {
    let _lock = IconStageLock::acquire();
    drop_empty_lucide_cache();
    topcoat::icon::iconify::BuildConfig::new()
        .icon_set("lucide")
        .stage()
        .unwrap_or_else(|err| panic!("stage lucide icons: {err}"));
}

/// An empty file still counts as cached, so remove it before staging.
fn drop_empty_lucide_cache() {
    let Some(path) = lucide_cache_json() else {
        return;
    };
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() == 0) {
        drop(std::fs::remove_file(path));
    }
}

/// `target/topcoat/cache/iconify/lucide.json`, matching Topcoat's cache layout.
fn lucide_cache_json() -> Option<PathBuf> {
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR")?);
    let build = out_dir.parent()?.parent()?;
    if build.file_name()? != "build" {
        return None;
    }
    let target = build.parent()?.parent()?;
    Some(target.join("topcoat/cache/iconify/lucide.json"))
}

/// Advisory lock held for the whole stage. The kernel releases it when this
/// file is dropped or the build script exits. The field is unread on purpose:
/// closing it is what unlocks.
#[allow(dead_code)]
struct IconStageLock(File);

impl IconStageLock {
    #[allow(clippy::panic, unsafe_code)]
    fn acquire() -> Self {
        let path = std::env::temp_dir().join("charter-lucide-stage.lock");
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .unwrap_or_else(|err| panic!("lucide stage lock: {err}"));
        loop {
            // SAFETY: `file` owns this descriptor. `LOCK_EX` blocks until this
            // process holds the lock, and the kernel drops it when `file`
            // closes, including when Cargo cancels the build script.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if rc == 0 {
                return Self(file);
            }
            let err = io::Error::last_os_error();
            if err.kind() == ErrorKind::Interrupted {
                continue;
            }
            panic!("lucide stage lock: {err}");
        }
    }
}
