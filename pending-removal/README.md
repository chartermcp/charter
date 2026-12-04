# Pending removal

These paths are scheduled for deletion and are not part of the public product.

| Path | What it was |
| --- | --- |
| `features/` | Internal feature briefs and pricing notes |
| `charterapp.dev/` | Superseded Topcoat marketing site, formerly `sites/charterapp.dev` |
| `license-server/` | Superseded Charter project for selling licenses |

The marketing site that ships is [`www/`](../www/).

## Crates that stayed

`crates/license` and `crates/license_signer` are still workspace members.

The `charter` binary depends on `crates/license` through `crates/cli` (`license = { path = "../license" }`). That crate checks a stored license key and decides which paid routes mount, so it stays in the workspace.

`crates/license_signer` stayed with it. The binary does not call that crate. `license-server/` ran it with `cargo run -p license_signer`.
