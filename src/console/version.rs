use laravel::console::{Console, command};

use crate::support::releases::{self, VersionReport};

/// Print the Charter version and look up GitHub Releases for a newer build.
#[command("version")]
pub async fn version(#[arg(long)] json: bool, console: &mut Console) -> laravel::Result<u8> {
    let report = releases::check(env!("CARGO_PKG_VERSION")).await;
    print_report(console, json, &report);
    Ok(0)
}

fn print_report(console: &mut Console, json: bool, report: &VersionReport) {
    if json {
        console.line(
            serde_json::json!({
                "version": report.version,
                "latest": report.latest,
                "update_available": report.update_available,
                "url": report.url,
                "error": report.error,
            })
            .to_string(),
        );
        return;
    }

    console.line(format!("charter {}", report.version));

    if let Some(error) = &report.error {
        console.warn(format!("Could not check GitHub Releases: {error}"));
        return;
    }

    match (report.update_available, report.latest.as_deref(), report.url.as_deref()) {
        (Some(true), Some(latest), Some(url)) => {
            console.line(format!("A newer release is available: {latest}"));
            console.line(url);
        }
        (Some(false), _, _) => {
            console.line("This is the latest release.");
        }
        _ => {
            console.warn("Could not check GitHub Releases: GitHub returned a release Charter could not use");
        }
    }
}
