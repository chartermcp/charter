import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { FilterInput } from '../../../components/console/FilterInput';
import { PageHeader } from '../../../components/console/PageHeader';
import { RoleBadge } from '../../../components/console/RoleBadge';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { StatusPill } from '../../../components/console/StatusPill';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { LedgerEntryDto } from '../../../types/console';

interface Props {
    entries: LedgerEntryDto[];
    total: number;
    limit: number;
    filterError: string | null;
    filters: {
        source: string;
        action: string;
        actor: string;
        since: string;
        search: string;
    };
}

const SOURCES = ['', 'console', 'cli', 'api', 'mcp'];
const WINDOWS = [
    { value: '', label: 'All time' },
    { value: '24h', label: 'Last 24h' },
    { value: '7d', label: 'Last 7 days' },
    { value: '30d', label: 'Last 30 days' },
];

const REDACTED = '[redacted]';

function extractChanges(data: unknown): Array<{ field: string; oldVal: string; newVal: string; redacted: boolean }> {
    if (typeof data !== 'object' || data === null) {
        return [];
    }
    const changes = (data as Record<string, unknown>).changes;
    if (typeof changes !== 'object' || changes === null) {
        return [];
    }
    return Object.entries(changes as Record<string, unknown>).map(([field, diff]) => {
        const obj = (diff ?? {}) as Record<string, unknown>;
        return {
            field,
            oldVal: JSON.stringify(obj.old ?? null),
            newVal: JSON.stringify(obj.new ?? null),
            redacted: obj.old === REDACTED && obj.new === REDACTED,
        };
    });
}

export default function LedgerIndex({ entries, total, limit, filterError, filters }: Props) {
    const [search, setSearch] = useState(filters.search);
    const [inspecting, setInspecting] = useState<LedgerEntryDto | null>(null);

    const navigate = (overrides: Partial<typeof filters> & { limit?: number }) => {
        router.get(
            '/console/ledger',
            {
                source: overrides.source ?? filters.source,
                action: overrides.action ?? filters.action,
                actor: overrides.actor ?? filters.actor,
                since: overrides.since ?? filters.since,
                search: overrides.search ?? search,
                limit: overrides.limit ?? limit,
            },
            { preserveState: true, preserveScroll: true, replace: true },
        );
    };

    useEffect(() => {
        if (search === filters.search) {
            return;
        }
        const timer = window.setTimeout(() => navigate({ search }), 260);
        return () => window.clearTimeout(timer);
    }, [search]);

    const inspectedChanges = inspecting ? extractChanges(inspecting.data) : [];

    return (
        <ConsoleLayout title="Audit Ledger" breadcrumbs={[{ label: 'System' }, { label: 'Audit Ledger' }]}>
            <PageHeader
                title="Audit Ledger"
                badges={<StatusPill label={`${total} entries`} tone="neutral" />}
                subtitle="Append-only immutable audit log of every schema, role, user, token, and config change across Console, CLI, API, and MCP."
            />

            <div className="mt-5 flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2">
                    <div className="flex items-center gap-1">
                        {SOURCES.map((src) => (
                            <button
                                key={src || 'all'}
                                type="button"
                                onClick={() => navigate({ source: src })}
                                className={`focus-ring rounded-full border px-2.5 py-1 font-mono text-[12px] font-medium transition-colors ${
                                    filters.source === src
                                        ? 'border-foreground bg-foreground text-ink'
                                        : 'border-line bg-surface text-muted hover:border-line-strong hover:text-foreground'
                                }`}
                            >
                                {src || 'all sources'}
                            </button>
                        ))}
                    </div>

                    <select
                        value={filters.since}
                        onChange={(event) => navigate({ since: event.target.value })}
                        className="focus-ring h-8 rounded-[8px] border border-line bg-input-bg px-2.5 text-[12.5px] text-foreground"
                    >
                        {WINDOWS.map((win) => (
                            <option key={win.value || 'all'} value={win.value}>
                                {win.label}
                            </option>
                        ))}
                    </select>
                </div>

                <FilterInput
                    value={search}
                    onChange={setSearch}
                    placeholder="Search actions, actors, payloads..."
                    className="w-full sm:w-72"
                />
            </div>

            {filterError && (
                <div className="mt-4 rounded-[10px] border border-danger/35 bg-danger/10 px-4 py-2.5 text-[13px] text-danger">
                    {filterError}
                </div>
            )}

            <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                {entries.length === 0 ? (
                    <div className="px-6 py-14 text-center text-[13.5px] text-muted">
                        No ledger entries match the current filters.
                    </div>
                ) : (
                    <div className="overflow-x-auto">
                        <table className="w-full border-collapse text-left text-[13.5px]">
                            <thead>
                                <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                    <th className="py-2.5 pl-4 pr-3 font-medium">When</th>
                                    <th className="py-2.5 pr-3 font-medium">Action</th>
                                    <th className="py-2.5 pr-3 font-medium">Object</th>
                                    <th className="py-2.5 pr-3 font-medium">Actor</th>
                                    <th className="py-2.5 pr-3 font-medium">Source</th>
                                    <th className="py-2.5 pr-4 font-medium">Summary</th>
                                </tr>
                            </thead>
                            <tbody>
                                {entries.map((entry) => (
                                    <tr
                                        key={entry.id}
                                        onClick={() => setInspecting(entry)}
                                        className="cursor-pointer border-b border-line last:border-b-0 transition-colors hover:bg-surface-subtle/70"
                                    >
                                        <td className="py-3 pl-4 pr-3 whitespace-nowrap font-mono text-[12px] text-muted">
                                            {entry.occurredAt.slice(0, 19).replace('T', ' ')}
                                        </td>
                                        <td className="py-3 pr-3 whitespace-nowrap font-mono text-[12.5px] font-medium text-foreground">
                                            {entry.action}
                                        </td>
                                        <td className="py-3 pr-3 whitespace-nowrap font-mono text-[12px] text-soft">
                                            {entry.objectLabel || '—'}
                                        </td>
                                        <td className="py-3 pr-3 whitespace-nowrap text-[13px] text-foreground">
                                            {entry.actor}
                                        </td>
                                        <td className="py-3 pr-3 whitespace-nowrap">
                                            <span className="rounded-[6px] border border-line bg-surface-subtle px-2 py-0.5 font-mono text-[11px] text-muted">
                                                {entry.source}
                                            </span>
                                        </td>
                                        <td className="max-w-xs truncate py-3 pr-4 font-mono text-[12px] text-muted">
                                            {entry.summary || '—'}
                                        </td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}

                {total > entries.length && (
                    <div className="flex items-center justify-between border-t border-line px-4 py-3 text-[13px] text-muted">
                        <span>
                            Showing latest {entries.length} of {total} entries
                        </span>
                        <ConsoleButton
                            variant="secondary"
                            size="sm"
                            onClick={() => navigate({ limit: Math.min(200, limit + 50) })}
                        >
                            Load more
                        </ConsoleButton>
                    </div>
                )}
            </div>

            <SlideOverDrawer
                open={Boolean(inspecting)}
                onClose={() => setInspecting(null)}
                title={inspecting?.action ?? ''}
                monoTitle
                badge={
                    inspecting && (
                        <span className="rounded-[6px] border border-line bg-surface-subtle px-2 py-0.5 font-mono text-[11px] text-muted">
                            {inspecting.source}
                        </span>
                    )
                }
                subtitle={inspecting ? `${inspecting.occurredAt} · ${inspecting.id}` : undefined}
            >
                {inspecting && (
                    <div className="space-y-5 text-[13px]">
                        <dl className="space-y-2.5 rounded-[10px] border border-line bg-surface-subtle p-3.5">
                            <div className="flex items-center justify-between gap-2">
                                <dt className="text-muted">Actor</dt>
                                <dd className="font-medium text-foreground">{inspecting.actor}</dd>
                            </div>
                            {inspecting.actorRoles.length > 0 && (
                                <div className="flex items-center justify-between gap-2">
                                    <dt className="text-muted">Roles</dt>
                                    <dd className="flex flex-wrap justify-end gap-1">
                                        {inspecting.actorRoles.map((role) => (
                                            <RoleBadge key={role} role={role} />
                                        ))}
                                    </dd>
                                </div>
                            )}
                            <div className="flex items-center justify-between gap-2">
                                <dt className="text-muted">Object</dt>
                                <dd className="font-mono text-[12px] text-foreground">
                                    {inspecting.objectLabel || '—'}
                                </dd>
                            </div>
                        </dl>

                        {inspectedChanges.length > 0 && (
                            <section className="space-y-2">
                                <h3 className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">
                                    Field changes
                                </h3>
                                <div className="divide-y divide-line overflow-hidden rounded-[10px] border border-line">
                                    {inspectedChanges.map((change) => (
                                        <div
                                            key={change.field}
                                            className="space-y-1 bg-surface-subtle p-3 font-mono text-[12px]"
                                        >
                                            <p className="font-medium text-foreground">{change.field}</p>
                                            {change.redacted ? (
                                                <p className="text-muted">Changed · values redacted</p>
                                            ) : (
                                                <>
                                                    <p className="text-danger">- {change.oldVal}</p>
                                                    <p className="text-success">+ {change.newVal}</p>
                                                </>
                                            )}
                                        </div>
                                    ))}
                                </div>
                            </section>
                        )}

                        <section className="space-y-2">
                            <h3 className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">
                                Event data
                            </h3>
                            <pre className="overflow-x-auto rounded-[10px] border border-line bg-code-bg p-3 font-mono text-[11.5px] leading-relaxed text-soft">
                                {JSON.stringify(inspecting.data, null, 2)}
                            </pre>
                        </section>

                        <section className="space-y-2">
                            <h3 className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">
                                Context &amp; scope
                            </h3>
                            <pre className="overflow-x-auto rounded-[10px] border border-line bg-code-bg p-3 font-mono text-[11.5px] leading-relaxed text-soft">
                                {JSON.stringify({ context: inspecting.context, scope: inspecting.scope }, null, 2)}
                            </pre>
                        </section>
                    </div>
                )}
            </SlideOverDrawer>
        </ConsoleLayout>
    );
}
