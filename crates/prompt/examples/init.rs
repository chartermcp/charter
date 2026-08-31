// An example's whole job is to print what it worked out, so the workspace ban
// on the print macros doesn't apply here.
#![allow(clippy::disallowed_macros, clippy::print_stdout)]

//! A sketch of what `charter init` might look like.
//!
//! Run it with `cargo run --example init`. Then try `cargo run --example init < /dev/null`
//! to see every prompt fall through to its default.

use std::path::PathBuf;

use prompt::{Ask, Confirm, Select};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let name = Ask::text("Project name")
        .default("charter")
        .validate(|s: &String| {
            if s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                Ok(())
            } else {
                Err("letters, digits, dashes and underscores only".into())
            }
        })
        .interact()?;

    let root: PathBuf = Ask::new("Project root")
        .default_labeled(PathBuf::from("."), ".")
        .interact()?;

    let port: u16 = Ask::new("Dev server port")
        .default(8080u16)
        .validate(|p: &u16| {
            if *p >= 1024 {
                Ok(())
            } else {
                Err("ports below 1024 need root".into())
            }
        })
        .interact()?;

    let mode = Select::new("Build mode", ["debug", "release"])
        .default(0)
        .interact()?;

    if !Confirm::new("Write charter.toml")
        .default(true)
        .interact()?
    {
        println!("aborted");
        return Ok(());
    }

    println!("{name} at {} on :{port} ({mode})", root.display());
    Ok(())
}
