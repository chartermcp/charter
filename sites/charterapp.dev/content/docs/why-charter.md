---
eyebrow: Introduction
title: Why Charter
lead: An API runtime built for MCP. One config file, one binary, every interface your API needs.
description: Why Charter: an API runtime built for MCP.
next_href: /docs/install/
next_title: Install
---

## The problem

Most API tools make you write the same thing several times. A new resource means a database model, validation, a route for each operation, a response shape and permission rules, usually copied from the last resource and edited by hand. When a field changes, every copy has to change with it.

That made sense when people wrote endpoints one at a time. It makes less sense now that agents call APIs too.

## MCP first

Agents now read and write data through APIs as often as people do, and they work best when an API describes itself completely. So we asked what an API would look like if it were designed for agents and people from the start.

Charter is our answer. MCP comes first, and REST and the CLI are built on the same definition.

## One config file, one binary

You describe your resources once, in a single config file: fields, relations, validation and who can do what. Charter reads that file and serves the API. There are no generated models or controllers to keep in step.

In production you deploy the same Charter binary you run locally, on its own or in a container, and then apply your config. Your schema is never baked into an image. What you test on your laptop is what runs in production.

## Built on standards

Charter doesn't invent its own formats. It uses the ones your tools and agents already read.

```cards
JSON:API|Every resource returns records, relationships and errors in the same shape.
OpenAPI|A spec generated from your config that agents and tooling read directly.
Docs|Reference docs served next to the API, plus an llms.txt for agents.
```

## One set of resources, three ways in

Charter ships as a CLI as well as a server. MCP, the REST API and the CLI all act on the same resources, so a record an agent creates over MCP shows up in the next API response and in the CLI.

There is nothing to keep in sync, because there is only one copy of your API: the config file.
