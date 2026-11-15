//! Keep `content/CHANGELOG.md` in step with the monorepo-root file when present.
//!
//! A full checkout (local cargo, Laravel Cloud) copies `../../CHANGELOG.md`
//! during the build. A build that only has this package directory must already
//! contain `content/CHANGELOG.md` (`scripts/sync-changelog.sh`).

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root_changelog = manifest_dir.join("../../CHANGELOG.md");
    let embedded = manifest_dir.join("content/CHANGELOG.md");

    cargo_rerun_if_changed(&root_changelog);
    cargo_rerun_if_changed(&embedded);

    if root_changelog.is_file() {
        if let Some(parent) = embedded.parent() {
            fs::create_dir_all(parent).expect("create content/");
        }
        fs::copy(&root_changelog, &embedded).expect("copy root CHANGELOG.md into content/");
        return;
    }

    if !embedded.is_file() {
        panic!(
            "missing {}; copy the repo-root CHANGELOG.md with \
             sites/charterapp.dev/scripts/sync-changelog.sh before building \
             (required when this package directory is the only source)",
            embedded.display()
        );
    }
}

fn cargo_rerun_if_changed(path: &Path) {
    let mut out = io::stdout().lock();
    writeln!(out, "cargo:rerun-if-changed={}", path.display()).expect("write cargo instruction");
}
