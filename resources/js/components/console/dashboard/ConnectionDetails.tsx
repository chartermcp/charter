import { useState } from 'react';

import type { ConnectionDetails as ConnectionDetailsData } from '../../../types/dashboard';
import { ConsoleButton } from '../ConsoleButton';
import { CheckIcon, CopyIcon, ExternalLinkIcon } from '../icons';

interface Props {
    connection: ConnectionDetailsData;
}

export function ConnectionDetails({ connection }: Props) {
    const [copiedKey, setCopiedKey] = useState<string | null>(null);
    const baseUrl = connection.baseUrl.replace(/\/$/, '');
    const endpoints = [
        { key: 'rest', label: 'REST', url: `${baseUrl}/v1/{resource}` },
        { key: 'mcp', label: 'MCP', url: `${baseUrl}/mcp` },
    ];

    const copyEndpoint = (key: string, value: string) => {
        void navigator.clipboard?.writeText(value);
        setCopiedKey(key);
        window.setTimeout(() => {
            setCopiedKey((current) => (current === key ? null : current));
        }, 1800);
    };

    return (
        <section className="overflow-hidden rounded-[14px] border border-line bg-surface">
            <div className="border-b border-line px-5 py-3.5">
                <h2 className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">Connect your clients</h2>
            </div>

            <ul className="divide-y divide-line">
                {endpoints.map((endpoint) => {
                    const copied = copiedKey === endpoint.key;

                    return (
                        <li
                            key={endpoint.key}
                            className="flex flex-wrap items-center gap-x-4 gap-y-2 px-5 py-3 text-[13px]"
                        >
                            <span className="w-12 shrink-0 font-medium text-foreground">{endpoint.label}</span>
                            <code className="min-w-0 flex-1 truncate font-mono text-[12.5px] text-soft">
                                {endpoint.url}
                            </code>
                            <ConsoleButton
                                variant="secondary"
                                size="sm"
                                onClick={() => copyEndpoint(endpoint.key, endpoint.url)}
                                aria-label={`Copy ${endpoint.label} endpoint`}
                            >
                                {copied ? (
                                    <CheckIcon className="size-3.5 text-success" />
                                ) : (
                                    <CopyIcon className="size-3.5" />
                                )}
                                {copied ? 'Copied' : 'Copy'}
                            </ConsoleButton>
                        </li>
                    );
                })}
            </ul>

            <div className="flex flex-wrap items-center justify-between gap-3 border-t border-line bg-surface-subtle/50 px-5 py-3 text-[12.5px] text-muted">
                <span>Requests use a bearer API token.</span>
                {(connection.docsEnabled || connection.openapiEnabled) && (
                    <span className="flex items-center gap-4">
                        {connection.docsEnabled && (
                            <a
                                href="/docs"
                                target="_blank"
                                rel="noopener noreferrer"
                                className="focus-ring inline-flex items-center gap-1 rounded font-medium text-accent-text hover:underline"
                            >
                                API docs
                                <ExternalLinkIcon className="size-3" />
                            </a>
                        )}
                        {connection.openapiEnabled && (
                            <a
                                href="/openapi.json"
                                target="_blank"
                                rel="noopener noreferrer"
                                className="focus-ring inline-flex items-center gap-1 rounded font-medium text-accent-text hover:underline"
                            >
                                OpenAPI
                                <ExternalLinkIcon className="size-3" />
                            </a>
                        )}
                    </span>
                )}
            </div>
        </section>
    );
}
