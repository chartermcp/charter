## What you need

- Ubuntu 22.04 or newer
- A Postgres database Charter can own
- A DNS name if you will terminate TLS in front of Charter

## Install the binary

```sh
curl -fsSL https://chartermcp.com/install.sh | sh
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
| `SERVER_HOST` | `127.0.0.1` behind a local reverse proxy, or `0.0.0.0` when callers reach the process directly |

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

Put TLS on a reverse proxy in front of Charter.

## Next steps

- [Deploy with Docker](/docs/docker)
- [Environment variables](/docs/environment-variables)
- [Requirements](/docs/requirements)
