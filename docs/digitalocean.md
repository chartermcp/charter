Create a managed Postgres database, then add a web service from `ghcr.io/chartermcp/charter:1.0.0-beta.1`. Set the HTTP port to `8000`.

## Environment

Required environment:

- `APP_ENV=production`
- `APP_KEY` from `charter key:generate`
- `CHARTER_LICENSE` for the public host
- `DATABASE_URL` from the managed database, with TLS if the provider requires it
- `APP_URL` set to the public app URL
- `SERVER_HOST=0.0.0.0` so the container accepts connections from outside itself

Health check path: `/up`.

## Apply config

After the first deploy, apply `charter.toml` with `charter config:import --apply` from a one-off job or a machine that can reach the database.

## Next steps

- [Deploy with Docker](/docs/docker)
- [Requirements](/docs/requirements)
- [Environment variables](/docs/environment-variables)
