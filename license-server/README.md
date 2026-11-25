# License server (superseded)

> **Superseded by [`www/`](../www/).** Accounts, Stripe Cashier checkout, webhooks,
> and PASETO minting now live in the Laravel marketing app. Keep this Charter
> project and `crates/license_signer` only for reference until production traffic
> uses `www/`.

This directory is a Charter project for selling Charter. Signup and the stored license key are ordinary Charter records. Payment is Stripe. A separate signer process creates the key.

The `charter` command does not create keys. A person copies the `token` from their `licenses` row and runs `charter license set`.

## Records

`license-server/charter.toml` defines two resources:

- `customers` is the paying account: Charter user id, email, plan, and Stripe customer id. A signed-in user can read only their own row.
- `licenses` is the issued key. The `token` field is a PASETO v4.public token. PASETO means Platform-Agnostic Security Tokens. Version 4 public mode is an Ed25519 signature the binary can check without a shared secret. The token names that user, the plan, and the dates.

Import it into the license deployment:

```sh
charter import config --path license-server/charter.toml --apply
```

Create an admin API key on that deployment and give it to the signer as `CHARTER_LICENSE_API_KEY`. Customers read their own license with their Charter session.

## Signer

`charter-license-signer` holds the private key. Build it from this repo:

```sh
cargo run -p license_signer -- keygen
```

`keygen` prints `CHARTER_LICENSE_SIGNING_KEY` and `CHARTER_LICENSE_TRUSTED_KEYS`. Keep the signing key on the signer only. Put the public key where customer binaries can trust it: `CHARTER_LICENSE_TRUSTED_KEYS`, or replace `crates/license/charter-license-1.pub` and rebuild. The committed public key has no private key in git.

Open a checkout after the person has a Charter user id:

```sh
charter-license-signer checkout \
  --user-id USER_UUID \
  --email ada@example.com \
  --plan pro
```

That calls Stripe Checkout. The session metadata includes `user_id`, `email`, and `plan`. Point Stripe's webhook at `http://SIGNER/stripe/webhook`.

Run the webhook listener:

```sh
CHARTER_LICENSE_SIGNING_KEY=... \
CHARTER_LICENSE_API_URL=https://license.example \
CHARTER_LICENSE_API_KEY=... \
STRIPE_WEBHOOK_SECRET=... \
cargo run -p license_signer -- serve
```

On `checkout.session.completed`, the signer checks Stripe's signature, signs a token, and writes the `customers` and `licenses` rows. A repeated event for the same user updates that license and keeps the same `license_id`.

## What the customer runs

```sh
charter license set 'v4.public....'
charter serve
```

`charter serve` reads `CHARTER_LICENSE_KEY` or the stored file. A missing or bad key leaves the process on the free tier. A key that still checks out keeps paid features on through `grace_until` when the license server cannot be reached.

`charter license refresh` re-reads the row when `CHARTER_LICENSE_URL` is set. A network failure leaves the stored key in place.
