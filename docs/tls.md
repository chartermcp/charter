`charter serve` can terminate TLS. Leave the TLS settings unset for plain HTTP. Do that when a reverse proxy or load balancer already terminates TLS.

> [!INFO]
> Serve flags are on [CLI](/docs/cli). Runtime settings are on [Environment variables](/docs/environment-variables).

## Default listener

`charter` with no command is the same as `charter serve`. Both listen on plain HTTP at `127.0.0.1:8000` unless `SERVER_HOST`, `SERVER_PORT`, `--host`, or `--port` say otherwise. Health is `GET /up`.

## Turn on TLS

Set a certificate with `--tls-cert` or `SERVER_TLS_CERT`. Set the key with `--tls-key` or `SERVER_TLS_KEY`. Use a PEM file path or PEM text. If you omit the key, Charter reads it from the cert file.

```sh
charter serve --host 0.0.0.0 --port 8443 \
  --tls-cert /etc/charter/tls/cert.pem \
  --tls-key /etc/charter/tls/key.pem
```

That port then speaks HTTPS only. Set `APP_URL` to the public `https://` URL. `SERVER_MAX_CONNECTIONS` and `SERVER_SHUTDOWN_TIMEOUT` still apply on the TLS listener. `SERVER_IDLE_TIMEOUT` and `SERVER_BODY_TIMEOUT` apply when TLS is unset.

```sh
curl -sS https://127.0.0.1:8443/up
```

If a private CA signed the certificate, pass that CA to curl:

```sh
curl -sS --cacert /etc/charter/tls/ca.pem https://charter.example.com/up
```

If a load balancer probes the origin over HTTP, leave TLS unset on Charter. An HTTPS probe also works.

## Require a client certificate

Set `--tls-client-ca` or `SERVER_TLS_CLIENT_CA` to a CA PEM file or PEM text. Clients must present a certificate signed by that CA.

```sh
charter serve --host 0.0.0.0 --port 8443 \
  --tls-cert /etc/charter/tls/cert.pem \
  --tls-key /etc/charter/tls/key.pem \
  --tls-client-ca /etc/charter/tls/client-ca.pem
```

```sh
curl -sS --cert /etc/charter/tls/client.pem --key /etc/charter/tls/client-key.pem \
  --cacert /etc/charter/tls/ca.pem https://charter.example.com/up
```

## PEM in the environment

```sh
SERVER_TLS_CERT=/etc/charter/tls/cert.pem
SERVER_TLS_KEY=/etc/charter/tls/key.pem
```

You may also put the PEM text in the variable. Prefer a file path in `.env` and in systemd `EnvironmentFile`. Those files handle multiline PEM poorly. Set PEM text in the process environment when you cannot mount a file.

## systemd

Put the certificate and key on disk, readable by the `charter` user. Point the environment file at those paths.

`/etc/charter/charter.env`:

```sh
APP_ENV=production
APP_URL=https://charter.example.com
SERVER_HOST=0.0.0.0
SERVER_PORT=8443
SERVER_TLS_CERT=/etc/charter/tls/cert.pem
SERVER_TLS_KEY=/etc/charter/tls/key.pem
```

The unit still runs `charter serve`. After restart:

```sh
curl -sS --cacert /etc/charter/tls/ca.pem https://127.0.0.1:8443/up
```

See [Install on Ubuntu](/docs/install-on-ubuntu).

## Docker

Mount the PEM files into the container and set the TLS variables to those paths.

```yaml
  charter:
    image: ghcr.io/chartermcp/charter:1.0.0-beta.1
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

```sh
curl -sS --cacert ./tls/ca.pem https://localhost:8443/up
```

See [Deploy with Docker](/docs/docker).

## Reverse proxy

Leave `SERVER_TLS_CERT`, `SERVER_TLS_KEY`, and `SERVER_TLS_CLIENT_CA` unset. Charter stays on plain HTTP. Terminate TLS on the proxy or load balancer and forward to Charter. Bind `SERVER_HOST=127.0.0.1` when the proxy is on the same host.

Cloudflare Authenticated Origin Pulls can stay on that proxy. Charter can also require the Cloudflare client CA. See [Mutual TLS with Cloudflare](/docs/mutual-tls-cloudflare).

## Certificates

Charter does not request Let's Encrypt certificates. It does not speak ACME. Issue the certificate with cert-manager, Caddy, a load balancer, or another issuer, then mount the files or set the PEM in the environment.

## Next steps

- [CLI](/docs/cli)
- [Environment variables](/docs/environment-variables)
- [Install on Ubuntu](/docs/install-on-ubuntu)
- [Deploy with Docker](/docs/docker)
- [Mutual TLS with Cloudflare](/docs/mutual-tls-cloudflare)
