use laravel::console::{Console, command};

use crate::console::error;
use crate::support::license::{self, LicenseReport};

/// Show the current host class, cached license result, and last check time.
#[command("license:status")]
pub async fn license_status(#[arg(long)] json: bool, console: &mut Console) -> laravel::Result<u8> {
    let result = async {
        let report = license::report_for_deployment().await;
        print_status(console, json, &report);
        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

fn print_status(console: &mut Console, json: bool, report: &LicenseReport) {
    if json {
        console.line(
            serde_json::json!({
                "host": report.host,
                "host_class": report.host_class,
                "status": report.status,
                "nag": report.nag,
                "cached": report.cached,
                "last_checked_at": report.last_checked_at,
                "message": report.message,
            })
            .to_string(),
        );
        return;
    }

    console.table(
        ["Host", "Class", "Status", "Cached", "Last check", "Nag"],
        [[
            report.host.clone().unwrap_or_else(|| String::from("—")),
            report.host_class.as_str().to_string(),
            report.status.as_str().to_string(),
            if report.cached {
                String::from("yes")
            } else {
                String::from("no")
            },
            report
                .last_checked_at
                .map(|timestamp| timestamp.to_string())
                .unwrap_or_else(|| String::from("—")),
            if report.nag {
                String::from("yes")
            } else {
                String::from("no")
            },
        ]],
    );

    if let Some(message) = &report.message {
        console.warn(message);
    }
}
