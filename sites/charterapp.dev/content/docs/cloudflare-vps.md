---
eyebrow: Guides
title: Cloudflare VPS
lead: Linux VPS behind Cloudflare with Authenticated Origin Pulls.
description: Charter on a Linux VPS behind Cloudflare Authenticated Origin Pulls.
draft: true
open_questions: Which Linux distro and host hardening steps should this guide recommend?|Which firewall ports and bind addresses are required for the API and plaintext /healthz listeners?|How should charter serve be supervised on the VPS (for example a systemd unit)?
next_href: /docs/environment-variables/
next_title: Environment variables
---

## What you need

- A Linux VPS with public reachability, and a domain you control
- A Cloudflare zone for that domain, DNS proxied (orange cloud)
- Charter on the VPS (channels: `/docs/install/`)
- A Cloudflare Origin Certificate (or any server cert Cloudflare accepts under Full / Full (strict)) for `--tls-cert` and `--tls-key`
- Cloudflare’s zone-level Authenticated Origin Pull client CA as `--tls-client-ca`
- A plaintext `--health-addr` on a port Cloudflare does not publish, so probes can hit `/healthz` without a client certificate

Without TLS flags, `charter serve` is a single plaintext listener. `charter dev` has no TLS flags.

> [!WARNING]
> The account-level mTLS CA (custom client certificates for traffic *to* Cloudflare) is a different bundle. Do not pass that as `--tls-client-ca` for Authenticated Origin Pulls.

## Set up a Linux VPS

Provision a Linux host, install Charter, and bind the API port plus a separate health port. Keep the Origin Certificate private key readable only by the Charter process.

Distro, firewall rules, and process supervisor are not covered here — use your host’s usual practice, then continue with DNS and TLS.

## Point the domain through Cloudflare

1. Add an A or AAAA record for the hostname that reaches the VPS.
2. Proxy the record (orange cloud).
3. Set SSL/TLS encryption mode to Full or Full (strict).

## Install Charter

Use any channel on Install (`/docs/install/`). On a Linux VPS, the install script or `ghcr.io/snaapi/charter` are the usual choices.

Confirm:

```sh
charter --version
```

Then follow Quickstart (`/docs/quickstart/`): `charter setup`, then `charter import config --path …`. Use `charter serve` in production, not `charter dev`.

## Enable Authenticated Origin Pulls

1. Create or download an Origin Certificate under SSL/TLS → Origin Server, and place the cert and key where the process can read them (or pass them as inline PEM — see Environment variables).
2. Download Cloudflare’s Authenticated Origin Pull CA PEM from `https://developers.cloudflare.com/ssl/static/authenticated_origin_pull_ca.pem` (SSL/TLS → Origin Server → Authenticated Origin Pulls also links it).
3. On SSL/TLS → Origin Server → Authenticated Origin Pulls, enable the zone-level toggle so Cloudflare presents its client certificate to the origin.

## Run charter serve

```sh
charter serve \
  --tls-cert /etc/charter/origin.pem \
  --tls-key /etc/charter/origin.key \
  --tls-client-ca /etc/charter/authenticated_origin_pull_ca.pem \
  --health-addr 127.0.0.1:3001
```

Same settings via env when flags are absent: `CHARTER_TLS_CERT`, `CHARTER_TLS_KEY`, `CHARTER_TLS_CLIENT_CA`, `CHARTER_HEALTH_ADDR`. A value is PEM when it contains `-----BEGIN`; otherwise it is a file path. Real newlines and the two-character sequence `\n` both count in `.env` files.

With cert, key, and client CA set:

- The API bind (`--host` / `--port`) speaks HTTPS and rejects handshakes that do not present a certificate chaining to the client CA. Direct callers that skip Cloudflare fail the handshake.
- `--health-addr` serves only `GET /healthz` in plaintext. Point load-balancer or kubelet probes there. Every other path on that listener is 404. `/readyz` stays on the API listener.

Omit `--tls-client-ca` and the listener still encrypts, but clients that present no certificate are accepted. That is enough for Full (strict) TLS to the origin; it does not enforce Authenticated Origin Pulls.

## Check it

From a host that can reach the origin IP (not through Cloudflare):

```sh
# Should fail the TLS handshake (no client cert).
curl -vk https://ORIGIN_IP/

# Should return 200 ok.
curl -sS http://127.0.0.1:3001/healthz
```

Through Cloudflare, requests succeed once the zone toggle is on and DNS is orange-clouded.
