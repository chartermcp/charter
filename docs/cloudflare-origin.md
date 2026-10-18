# Cloudflare Authenticated Origin Pulls

Run `charter serve` behind Cloudflare so the origin only accepts HTTPS that
presents Cloudflare’s client certificate. Absent TLS flags, serve stays a
single plaintext listener; this walkthrough is for the optional mTLS path.

`charter dev` is unchanged and has no TLS flags.

## What you need

- A Cloudflare Origin Certificate (or any server cert Cloudflare will accept
  under Full / Full (strict)) for the HTTPS listener: `--tls-cert` /
  `--tls-key`.
- Cloudflare’s zone-level Authenticated Origin Pull client CA as
  `--tls-client-ca`. Download it from
  [Cloudflare’s SSL docs](https://developers.cloudflare.com/ssl/static/authenticated_origin_pull_ca.pem)
  (SSL/TLS → Origin Server → Authenticated Origin Pulls also links it).
- A plaintext `--health-addr` on a port Cloudflare does **not** publish, so
  probes can hit `/healthz` without a client certificate.

The account-level mTLS CA (custom client certificates for traffic *to*
Cloudflare) is a different bundle. Do not pass that as `--tls-client-ca` for
Authenticated Origin Pulls.

## Enable Authenticated Origin Pulls

1. Set the zone SSL/TLS encryption mode to Full or Full (strict).
2. Create or download an Origin Certificate under SSL/TLS → Origin Server, and
   place the cert and key where the process can read them (or pass them as
   inline PEM — see [env-vars.md](env-vars.md#tls-charter-serve-only)).
3. Download the Authenticated Origin Pull CA PEM linked above.
4. On SSL/TLS → Origin Server → Authenticated Origin Pulls, enable the
   zone-level toggle so Cloudflare presents its client certificate to the
   origin.

## Run charter

```sh
charter serve \
  --host 0.0.0.0 \
  --port 443 \
  --tls-cert /etc/charter/origin.pem \
  --tls-key /etc/charter/origin.key \
  --tls-client-ca /etc/charter/authenticated_origin_pull_ca.pem \
  --health-addr 127.0.0.1:3001
```

Same settings via the environment (`CHARTER_TLS_CERT`, `CHARTER_TLS_KEY`,
`CHARTER_TLS_CLIENT_CA`, `CHARTER_HEALTH_ADDR`) work when the flags are
absent. A value is PEM when it contains `-----BEGIN`; otherwise it is a file
path. Real newlines and the two-character sequence `\n` both count in `.env`
files.

With cert, key, and client CA set:

- The API bind (`--host` / `--port`) speaks HTTPS and rejects handshakes that
  do not present a certificate chaining to the client CA. Direct callers that
  skip Cloudflare fail the handshake.
- `--health-addr` serves only `GET /healthz` in plaintext. Point load-balancer
  or kubelet probes there. Every other path on that listener is 404.
  `/readyz` stays on the API listener.

Omit `--tls-client-ca` and the listener still encrypts, but clients that
present no certificate are accepted. That is enough for Full (strict) TLS to
the origin; it does not enforce Authenticated Origin Pulls.

## Check it

From a host that can reach the origin IP (not through Cloudflare):

```sh
# Should fail the TLS handshake (no client cert).
curl -vk https://ORIGIN_IP/

# Should return 200 ok.
curl -sS http://127.0.0.1:3001/healthz
```

Through Cloudflare, proxied requests should succeed once the zone toggle is
on and DNS is orange-clouded.
