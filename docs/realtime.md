There is no Server-Sent Events stream. Clients read JSON:API on `/v1`.

## Poll for changes

`GET /v1/{resource}` and `GET /v1/{resource}/{id}` return JSON. An `Accept: text/event-stream` header does not open a live stream.

Poll those GET paths when a client needs later changes. Permissions still apply on every request.

```sh
curl http://127.0.0.1:8000/v1/posts \
  -H "Authorization: Bearer $CHARTER_TOKEN"
```

## Next steps

Registry changes are recorded in the ledger.

- [REST API](/docs/rest-api)
- [CLI](/docs/cli)
- [Webhooks](/docs/webhooks)
