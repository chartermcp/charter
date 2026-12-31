## What you need

- Ubuntu 22.04 or newer
- A Postgres database Charter can own
- A DNS name if callers will use HTTPS

## Install the binary

```sh
curl -fsSL https://chartermcp.com/install | sh
charter --version
```

## Configure the environment

Create `/etc/charter/charter.env`:

| Variable | Value |
| --- | --- |
| `APP_ENV` | `production` |
| `APP_KEY` | from `charter key:generate` |
| `DATABASE_URL` | Postgres URL Charter can own |
| `APP_URL` | Public URL |
| `CHARTER_LICENSE` | License token for a public host |
| `CACHE_STORE` | `database`, so a token revoked from the CLI stops working in `serve` |
| `QUEUE_CONNECTION` | `database`. `charter serve` starts the worker that delivers webhooks |
| `CHARTER_TRUSTED_PROXIES` | The reverse proxy address, when login rate limits should see each client's IP |
| `SERVER_HOST` | `127.0.0.1` behind a local reverse proxy, or `0.0.0.0` when callers reach the process directly |
| `SERVER_TLS_CERT` | PEM file path or PEM text, when Charter terminates TLS |
| `SERVER_TLS_KEY` | PEM file path or PEM text. Omit it when the cert file also holds the key |
| `SERVER_TLS_CLIENT_CA` | PEM file path or PEM text, when clients must present a certificate signed by that CA |

## Run with systemd

```ini
[Unit]
Description=Charter
After=network.target postgresql.service

[Service]
EnvironmentFile=/etc/charter/charter.env
ExecStart=/usr/local/bin/charter serve
Restart=on-failure
User=charter

[Install]
WantedBy=multi-user.target
```

The release binary unpacks `/docs`, `/login`, and `/console` on its own, so the unit does not need `WorkingDirectory=` or a copy of `resources/views`. Set `APP_BASE_PATH` in the environment file only when those files should load from a custom directory. `APP_BASE_PATH` in a `.env` file is ignored for locating that file; put it in the process environment.

```sh
sudo systemctl enable --now charter
curl -sS http://127.0.0.1:8000/up
```

## TLS

Leave the TLS variables unset and put TLS on a reverse proxy in front of Charter. Bind `SERVER_HOST=127.0.0.1` in that setup.

To terminate TLS on Charter, set `SERVER_HOST=0.0.0.0`, set `APP_URL` to the public `https://` URL, and point `SERVER_TLS_CERT` at a PEM file the `charter` user can read. That port then speaks HTTPS only.

```sh
curl -sS https://127.0.0.1:8000/up
```

Issue the certificate with cert-manager, Caddy, a load balancer, or another issuer, then put the files where the `charter` user can read them. Charter does not request Let's Encrypt certificates. File paths, PEM text, systemd, and mTLS are on [TLS](/docs/tls).

## Next steps

- [TLS](/docs/tls)
- [Deploy with Docker](/docs/docker)
- [Environment variables](/docs/environment-variables)
- [Requirements](/docs/requirements)
