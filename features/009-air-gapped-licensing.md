# Air-gapped licensing

| Metadata | Value |
| --- | --- |
| ID | 009 |
| Status | Done |
| Plan | Enterprise |
| Tags | licensing, pro |

## Description

One Charter binary. Paid features turn on when the process has a license key that we signed. The check works offline. A missing or bad key leaves the process running on the free tier. A key that still verifies keeps paid features on through a grace period when the license server cannot be reached.

`charter` and `charter-pro` are one binary. Paid routes stay unmounted until `charter license set` stores a key that checks out. The license Charter project is `license-server/charter.toml`. The signer is `charter-license-signer`. A live Stripe account and the production private key are still deployment setup.

## Business benefit

Customers in restricted or disconnected networks can run paid Charter without depending on a live license server for uptime. They buy a key on the website and can carry that key onto a machine that never calls home.

## Plan

**Enterprise** for air-gapped use: download the key and run it on a machine that does not call us. Pro is the paid tier the key unlocks (web console, organizations, invitations, collaboration, and SSO). Enterprise includes Pro.

## How a key is issued

The command line does not create keys or licenses. `charter setup` stays a local project scaffold and does not take part in licensing.

A person signs up on a Charter server we run, then pays with Stripe. The Stripe payment is tied to their Charter user id. Stripe notifies that deployment, and the webhook is checked with Stripe's signature before a key is issued.

A signer we operate creates the key. The key is a PASETO v4.public token (Platform-Agnostic Security Tokens, version 4, public mode), signed with Ed25519. The payload names that user:

- `license_id`
- `sub` (Charter user id)
- `email`
- `org_id`, when the plan is for a team
- `plan` and `features`
- `iat`, `exp`, and `grace_until`

The footer carries `kid` so a signing key can rotate and older tokens still check. The private signing key stays with the signer. Customer binaries contain the matching public key and only verify the token.

PASETO v4.local is not the format. That mode encrypts with a shared secret, and checking it would require putting that secret in every binary.

The signer writes the token onto a `licenses` record through that Charter server's API, using a service account. Signup, the customer record, and the stored license are ordinary Charter data. The account page shows the key, and the person can copy it again later. A replayed payment webhook updates the existing license for that user.

`license-server/charter.toml` is the import for that deployment:

- `customers` holds the paying account, the Charter user, the Stripe customer id, and the plan. Row access is limited to that user.
- `licenses` holds the user id, org id, plan, features, expiry, grace, and the PASETO string.

## How the program checks a key

`charter license set` stores a pasted token. `CHARTER_LICENSE_KEY` is the environment form of the same string. The check accepts the token only when the version is `v4.public`, the signature matches the baked-in public key, `kid` is recognized, and the dates are inside the grace window. The string is stored only after that check succeeds.

`charter serve` reads the stored token at startup and mounts paid routes only when the claims allow them. Existing `--no-*` switches still force a feature off. `charter serve` does not call signup, payment, or the signer.

No key, a bad signature, or a key past `grace_until`: the free tier (API, terminal console, OpenTelemetry). The process keeps running.

A pasted key works on any machine that has the string. It names the user in the claims. It is not tied to one computer. Expiry limits how long a copied key works. Revoking a key early shows up the next time `charter license refresh` can re-read that `license_id` from our Charter server. If that refresh cannot reach the server and the current time is still before `grace_until`, the stored token keeps working.

Enterprise air-gap: the account page lets someone download the token and carry it to a machine that never calls us. Renewal is a new token from the website before `exp`. The grace window covers the overlap.

## Where it lives

- `charter license set` stores a pasted key. `charter serve` checks it at startup.
- `license-server/charter.toml` is the license server's resources.
- `charter-license-signer` checks the Stripe webhook and writes the token.
