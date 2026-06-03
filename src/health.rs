//! `snaapi health` — probe a running server's health endpoint and exit
//! non-zero if it is not OK.
//!
//! This is the container HEALTHCHECK probe. The distroless image has no shell
//! or curl/wget, so the binary probes itself: it GETs `/healthz` (or `/readyz`
//! with `--ready`) on the `--endpoint` (default `http://localhost:3000`, which
//! is the server's own address from inside the container) and maps a non-2xx
//! response — or any connection failure — to a non-zero exit so Docker marks
//! the container unhealthy.

use std::time::Duration;

use reqwest::Client;

use crate::CliError;

/// A health probe should fail fast rather than hang the HEALTHCHECK; keep the
/// whole request inside Docker's default 30s timeout with margin to spare.
const TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) async fn run(endpoint: &str, ready: bool) -> Result<(), CliError> {
    let base = endpoint.trim_end_matches('/');
    let path = if ready { "readyz" } else { "healthz" };
    let url = format!("{base}/{path}");

    let client = Client::builder().timeout(TIMEOUT).build()?;
    let status = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("health check failed: could not reach {url}: {e}"))?
        .status();

    if status.is_success() {
        println!("ok: {status} {url}");
        Ok(())
    } else {
        Err(format!("health check failed: {status} from {url}").into())
    }
}
