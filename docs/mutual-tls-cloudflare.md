Charter listens on plain HTTP and has no TLS listener of its own.

## What Cloudflare sends

Authenticated Origin Pulls make Cloudflare present a client certificate when it connects to your origin.

## Proxy to Charter

Terminate TLS at Cloudflare or at a reverse proxy that already trusts Cloudflare, then forward to Charter.

Keep Charter on a private port. Allow origin traffic only from Cloudflare IP ranges. Health is `GET /up`.

## Next steps

- [Install on Ubuntu](/docs/install-on-ubuntu)
- [Environment variables](/docs/environment-variables)
