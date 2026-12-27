Charter can terminate TLS and mTLS. Cloudflare Authenticated Origin Pulls can stay on a reverse proxy. Charter can also require the Cloudflare client CA.

## What Cloudflare sends

Authenticated Origin Pulls make Cloudflare present a client certificate when it connects to your origin.

## Proxy to Charter

Leave the TLS settings unset. Terminate TLS at Cloudflare or at a reverse proxy that already trusts Cloudflare, then forward to Charter.

Keep Charter on a private port. Allow origin traffic only from Cloudflare IP ranges. Health is `GET /up`.

## Terminate mTLS on Charter

Set `SERVER_TLS_CERT` (or `--tls-cert`) and `SERVER_TLS_CLIENT_CA` (or `--tls-client-ca`) to the origin certificate and the Cloudflare origin-pull CA. Use a PEM file path or PEM text. If you omit `SERVER_TLS_KEY` and `--tls-key`, Charter reads the key from the cert file.

That port then speaks HTTPS only. Clients must present a certificate signed by that CA. Set `APP_URL` to the public `https://` URL. Health is `GET /up` over HTTPS.

See [TLS](/docs/tls).

## Next steps

- [TLS](/docs/tls)
- [Install on Ubuntu](/docs/install-on-ubuntu)
- [Environment variables](/docs/environment-variables)
