use std::ffi::OsStr;
use std::process::ExitCode;

// mimalloc handles a server's many small, short-lived allocations across threads faster than the system allocator...
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    // `--version` has to work on a fresh install, before Postgres exists. The framework
    // boots the application first and then prints its own version, so handle the flag here.
    if is_version_request(std::env::args_os().skip(1)) {
        println!("charter {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    app::configure().run()
}

fn is_version_request(args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> bool {
    let mut saw_version = false;

    for arg in args {
        let arg = arg.as_ref();
        if arg == "--" {
            break;
        }

        if arg == "--version" || arg == "-V" {
            saw_version = true;
            continue;
        }

        if is_global_option(arg) {
            continue;
        }

        return false;
    }

    saw_version
}

fn is_global_option(arg: &OsStr) -> bool {
    let Some(arg) = arg.to_str() else {
        return false;
    };

    matches!(arg, "--verbose" | "--quiet" | "--no-interaction")
        || arg.strip_prefix('-').is_some_and(|flags| {
            !flags.is_empty() && !flags.starts_with('-') && flags.chars().all(|flag| matches!(flag, 'v' | 'q' | 'n'))
        })
}

#[cfg(test)]
mod tests {
    use super::is_version_request;

    #[test]
    fn version_flags_without_a_command_are_a_version_request() {
        assert!(is_version_request(["--version"]));
        assert!(is_version_request(["-V"]));
        assert!(is_version_request(["-v", "--version"]));
        assert!(is_version_request(["--verbose", "-V"]));
        assert!(is_version_request(["-n", "--version"]));
    }

    #[test]
    fn a_command_or_other_flag_is_not_a_version_request() {
        assert!(!is_version_request(Vec::<&str>::new()));
        assert!(!is_version_request(["serve"]));
        assert!(!is_version_request(["--help"]));
        assert!(!is_version_request(["serve", "--version"]));
        assert!(!is_version_request(["--version", "serve"]));
        assert!(!is_version_request(["--", "--version"]));
    }
}
