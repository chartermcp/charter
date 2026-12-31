Charter is a single binary or container image. Almost everything it needs lives in Postgres. Before you [Install](/docs/install) or deploy, confirm the checklist below.

## Server checklist

- A supported Charter build for Linux or Apple silicon Mac, or the published container image
- PostgreSQL 13 or newer. Compose examples use Postgres 17
- A network path from Charter to Postgres on the host and port in `DATABASE_URL`
- Enough file descriptors and memory for HTTP workers and the connection pool

Charter does not need Redis, a separate queue broker, or a language runtime such as Node or PHP. Background jobs use tables in the same Postgres database. When `CACHE_STORE` is unset, token lookups use that database too. `charter serve` starts a queue worker unless `QUEUE_CONNECTION` is `sync` or `discard`. The release binary includes the HTML UI, so `/docs`, `/login`, and `/console` do not need a source checkout or a `WorkingDirectory` that contains `resources/views`.

## Database connection

Every database-backed command needs `DATABASE_URL`. The value must start with `postgres://` or `postgresql://`.

```sh
DATABASE_URL=postgres://pguser:pgpassword@localhost:5432/pgdb
```

You may add `sslmode=require` when the server expects TLS. `charter new` writes a Compose Postgres URL into `.env`.

> [!WARNING]
> Point `DATABASE_URL` at a database Charter may own. Schema migrations and resource create or delete change tables in that database.

## Postgres features Charter uses

- `gen_random_uuid()` for primary keys
- `jsonb` columns and operators for resource records and registry metadata
- GIN indexes on `jsonb`, plus btree expression indexes on individual keys
- `FOR UPDATE SKIP LOCKED` so several workers can share the job queue
- `CREATE TABLE`, `CREATE INDEX`, and `DROP TABLE` for registry migrations and each resource table

## Database role privileges

Give Charter its own login role and database when you can. Owning the database is the simplest limited setup:

```sql
CREATE ROLE charter LOGIN PASSWORD 'replace-me';
CREATE DATABASE charter OWNER charter;
```

When the database already exists, grant only what Charter uses:

```sql
GRANT CONNECT ON DATABASE charter TO charter;
GRANT USAGE, CREATE ON SCHEMA public TO charter;
```

> [!INFO]
> Setting `CHARTER_AUTO_MIGRATE=false` skips the startup migration pass. Creating or deleting a resource still creates or drops that resource's data table.

## Application key and license

Production needs `APP_KEY`. Generate one with `charter key:generate`. A public host also needs `CHARTER_LICENSE`. Private hosts such as `localhost` may omit it. An unlicensed public host still serves; operators see a log warning. Details: [Environment variables](/docs/environment-variables).

Health is `GET /up`.

## TLS

Terminate TLS on a reverse proxy, a load balancer, or on `charter serve` with `SERVER_TLS_CERT`. When Charter terminates TLS, that port speaks HTTPS only. Health is still `GET /up`. Charter does not request Let's Encrypt certificates. Mount a certificate issued elsewhere. See [TLS](/docs/tls).

## Next steps

- [Install](/docs/install)
- [Quickstart](/docs/quickstart)
- [TLS](/docs/tls)
- [Deploy with Docker](/docs/docker)
- [Install on Ubuntu](/docs/install-on-ubuntu)
