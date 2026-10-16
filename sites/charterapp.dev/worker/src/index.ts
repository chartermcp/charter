/**
 * Cloudflare Worker → Charter Topcoat container (port 8080).
 * Official `@cloudflare/containers` Container class + Wrangler deploy.
 *
 * Auth: `npx wrangler login` or env `CLOUDFLARE_API_TOKEN` (never commit tokens).
 *
 * `GET /install.sh` is served from this Worker (TypeScript-built shell text)
 * and does not wake the container. See install-sh.ts.
 */

import { Container, getContainer } from "@cloudflare/containers";
import { DOWNLOADS_BASE_URL, installShScript } from "./install-sh";

export interface Env {
  CHARTER_APP: DurableObjectNamespace<CharterApp>;
  SITE_ORIGIN?: string;
  /** Optional override for the default CDN baked into /install.sh. */
  DOWNLOADS_BASE_URL?: string;
}

export class CharterApp extends Container<Env> {
  defaultPort = 8080;
  sleepAfter = "30m";
  envVars: Record<string, string> = {
    HOST: "0.0.0.0",
    PORT: "8080",
    SITE_ORIGIN: "https://charterapp.dev",
  };

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.envVars = {
      HOST: "0.0.0.0",
      PORT: "8080",
      SITE_ORIGIN: env.SITE_ORIGIN ?? "https://charterapp.dev",
    };
  }
}

const INSTALL_HEADERS = {
  "content-type": "text/plain; charset=utf-8",
  // Built into the Worker; updates only on deploy. Short TTL so curl|sh
  // picks up a new script soon after a site deploy without thrashing the edge.
  "cache-control": "public, max-age=300",
} as const;

function installShResponse(method: string, env: Env): Response {
  const script = installShScript(
    env.DOWNLOADS_BASE_URL?.trim() || DOWNLOADS_BASE_URL,
  );
  if (method === "HEAD") {
    return new Response(null, { status: 200, headers: INSTALL_HEADERS });
  }
  return new Response(script, {
    status: 200,
    headers: INSTALL_HEADERS,
  });
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    if (
      url.pathname === "/install.sh" &&
      (request.method === "GET" || request.method === "HEAD")
    ) {
      return installShResponse(request.method, env);
    }

    try {
      // One shared instance for the marketing site (stateless SSR).
      return await getContainer(env.CHARTER_APP, "charter-web").fetch(request);
    } catch (error) {
      console.error("Container proxy failed:", error);
      return new Response(
        "Application container is starting or unavailable. Retry shortly.",
        {
          status: 502,
          headers: { "content-type": "text/plain; charset=utf-8" },
        },
      );
    }
  },
};
