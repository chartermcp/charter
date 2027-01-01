The image entrypoint is the `charter` binary. The default command is `charter serve`.

> [!INFO]
> Prefer a binary on the host with systemd? See [Install on Ubuntu](/docs/install-on-ubuntu).

## What you need

- Docker Engine
- Docker Compose
- A Postgres database Charter can own

## Create a Compose file

Pin the image to a release from [Install](/docs/install). `charter new` can write a local Compose file for Postgres. The default bind address is `127.0.0.1`, so a container must set `SERVER_HOST=0.0.0.0`.

```yaml
services:
  postgres:
    image: postgres:17-alpine
    environment:
      POSTGRES_USER: pguser
      POSTGRES_PASSWORD: pgpassword
      POSTGRES_DB: pgdb
    volumes:
      - postgres_data:/var/lib/postgresql/data

  charter:
    image: ghcr.io/chartermcp/charter:1.0.0-rc.2
    depends_on:
      - postgres
    ports:
      - "8000:8000"
    environment:
      APP_ENV: production
      APP_KEY: "replace-with-charter-key-generate"
      CHARTER_LICENSE: "replace-with-license-token"
      DATABASE_URL: "postgres://pguser:pgpassword@postgres:5432/pgdb"
      APP_URL: "http://localhost:8000"
      SERVER_HOST: "0.0.0.0"
      SERVER_PORT: "8000"
      CACHE_STORE: "database"
      QUEUE_CONNECTION: "database"

volumes:
  postgres_data:
```

Generate `APP_KEY` with `charter key:generate`. Keep secrets out of version control. A public `APP_URL` needs `CHARTER_LICENSE`.

> [!WARNING]
> Do not publish Postgres to the host in production.

## Start Charter

```sh
docker compose up -d
curl -sS http://localhost:8000/up
```

## TLS

Leave the TLS variables unset when a reverse proxy or the platform load balancer terminates TLS. Charter stays on plain HTTP.

To terminate TLS in the container, mount the PEM files and set `SERVER_TLS_CERT` and `SERVER_TLS_KEY` to those paths. PEM text also works. If you omit `SERVER_TLS_KEY`, Charter reads the key from the cert file. The port then speaks HTTPS only.

```yaml
  charter:
    image: ghcr.io/chartermcp/charter:1.0.0-rc.2
    ports:
      - "8443:8443"
    volumes:
      - ./tls:/tls:ro
    environment:
      APP_ENV: production
      APP_URL: "https://localhost:8443"
      SERVER_HOST: "0.0.0.0"
      SERVER_PORT: "8443"
      SERVER_TLS_CERT: /tls/cert.pem
      SERVER_TLS_KEY: /tls/key.pem
```

Set `APP_URL` to the public `https://` URL. Health is `GET /up` over HTTPS:

```sh
curl -sS --cacert ./tls/ca.pem https://localhost:8443/up
```

Set `SERVER_TLS_CLIENT_CA` to require a client certificate signed by that CA.

Issue the certificate with cert-manager, Caddy, a load balancer, or another issuer, then mount the files. Charter does not request Let's Encrypt certificates. See [TLS](/docs/tls).

## Apply your config

The schema is not baked into the image. After the stack is up:

```sh
docker compose run --rm charter config:import --path charter.toml --apply
```

Use `charter serve` in this stack. Production needs `APP_KEY`. Set `APP_URL` to the public URL callers use.

## Update Charter

1. Pick a newer image tag from [Install](/docs/install).
2. Change the `image:` line.
3. Pull and recreate:

```sh
docker compose pull charter
docker compose up -d
```

## Next steps

- [TLS](/docs/tls)
- [Install on Ubuntu](/docs/install-on-ubuntu)
- [Requirements](/docs/requirements)
- [Environment variables](/docs/environment-variables)
