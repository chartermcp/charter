import { Link } from '@inertiajs/react';

import type { RecentChange } from '../../../types/dashboard';

interface Props {
    changes: RecentChange[];
}

export function RecentChanges({ changes }: Props) {
    return (
        <section className="overflow-hidden rounded-[14px] border border-line bg-surface">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-5 py-3.5">
                <h2 className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">Recent changes</h2>
                <Link
                    href="/console/ledger"
                    className="focus-ring shrink-0 rounded text-[12.5px] font-medium text-accent-text hover:underline"
                >
                    Audit Ledger →
                </Link>
            </div>

            {changes.length === 0 ? (
                <p className="px-5 py-8 text-center text-[13px] text-muted">No changes recorded yet.</p>
            ) : (
                <ul className="divide-y divide-line">
                    {changes.map((change) => (
                        <li
                            key={change.id}
                            className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1 px-5 py-3 text-[12.5px] md:grid-cols-[9rem_minmax(0,1.4fr)_minmax(0,1fr)_4.5rem_4rem]"
                        >
                            <span className="truncate font-mono text-[12px] font-medium text-foreground">
                                {change.action}
                            </span>
                            <span className="hidden truncate font-mono text-[12px] text-soft md:block">
                                {change.objectLabel || '—'}
                            </span>
                            <span className="hidden truncate text-muted md:block" title={change.actor}>
                                {change.actor}
                            </span>
                            <span className="justify-self-start rounded-[6px] border border-line bg-surface-subtle px-1.5 py-0.5 font-mono text-[11px] text-muted md:justify-self-auto">
                                {change.source}
                            </span>
                            <time
                                dateTime={change.occurredAt}
                                className="text-right font-mono text-[11.5px] text-faint tabular-nums"
                            >
                                {change.relativeTime}
                            </time>
                            <span className="col-span-2 flex min-w-0 gap-3 text-[12px] text-soft md:hidden">
                                <span className="truncate font-mono">{change.objectLabel || '—'}</span>
                                <span className="truncate text-muted">{change.actor}</span>
                            </span>
                        </li>
                    ))}
                </ul>
            )}
        </section>
    );
}
