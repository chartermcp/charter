import { Link } from '@inertiajs/react';
import type { ResourceDistributionData } from '../../../types/dashboard';
import { StatusPill } from '../StatusPill';

interface Props {
    data: ResourceDistributionData;
    windowLabel: string;
}

export function ResourceDistributionCard({ data, windowLabel }: Props) {
    const { items, totalBindings, totalResources } = data;
    const maxRecords = Math.max(1, ...items.map((item) => item.totalRecords));
    const visibleItems = items.slice(0, 6);

    return (
        <section className="flex flex-col justify-between rounded-xl border border-line bg-surface p-5 shadow-[0_1px_2px_rgba(0,0,0,0.03)]">
            <div>
                <div className="flex items-start justify-between gap-2">
                    <div>
                        <h2 className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">
                            Resources &amp; Record Distribution
                        </h2>
                        <p className="mt-0.5 text-[12px] text-soft">
                            Live rows per resource · existing vs. added ({windowLabel})
                        </p>
                    </div>
                    <Link
                        href="/console/fields"
                        className="focus-ring shrink-0 rounded text-[12px] font-medium text-accent-text hover:underline"
                    >
                        Schema →
                    </Link>
                </div>

                {visibleItems.length === 0 ? (
                    <div className="mt-5 flex h-[212px] flex-col items-center justify-center rounded-lg border border-dashed border-line bg-surface-subtle/50 px-6 text-center">
                        <p className="text-[13px] font-medium text-foreground">No resources defined yet</p>
                        <p className="mt-1 max-w-xs text-[12px] text-soft">
                            Create your first resource to provision a table and start storing structured records.
                        </p>
                    </div>
                ) : (
                    <div className="mt-4 space-y-3">
                        {visibleItems.map((item) => {
                            const totalPct =
                                item.totalRecords > 0
                                    ? Math.max(3, Math.round((item.totalRecords / maxRecords) * 100))
                                    : 0;
                            const addedShareOfBar =
                                item.totalRecords > 0
                                    ? Math.min(100, Math.round((item.addedInWindow / item.totalRecords) * 100))
                                    : 0;
                            const existingShareOfBar = Math.max(0, 100 - addedShareOfBar);

                            return (
                                <Link
                                    key={item.name}
                                    href={item.href}
                                    className="focus-ring group block rounded-lg px-2 py-1.5 -mx-2 transition-colors hover:bg-surface-subtle"
                                >
                                    <div className="grid grid-cols-[minmax(0,1fr)_auto_auto_auto] items-center gap-3">
                                        <div className="flex min-w-0 items-center gap-2">
                                            <span className="truncate font-mono text-[12.5px] font-medium text-foreground group-hover:text-accent-text">
                                                {item.name}
                                            </span>
                                            <span className="hidden font-mono text-[11px] text-faint sm:inline">
                                                {item.fieldBindings} {item.fieldBindings === 1 ? 'field' : 'fields'}
                                            </span>
                                        </div>

                                        <span className="font-mono text-[12px] font-medium text-foreground tabular-nums">
                                            {item.totalRecords.toLocaleString()}
                                        </span>

                                        <span className="w-16 text-right font-mono text-[11px] tabular-nums text-accent-text">
                                            {item.addedInWindow > 0 ? `+${item.addedInWindow.toLocaleString()}` : '—'}
                                        </span>

                                        <StatusPill
                                            label={item.provisioned ? 'Provisioned' : 'Pending'}
                                            tone={item.provisioned ? 'enabled' : 'warning'}
                                        />
                                    </div>

                                    <div className="mt-1.5 h-1.5 w-full overflow-hidden rounded-full bg-surface-subtle">
                                        {totalPct > 0 && (
                                            <div
                                                className="flex h-full overflow-hidden rounded-full"
                                                style={{ width: `${totalPct}%` }}
                                            >
                                                {existingShareOfBar > 0 && (
                                                    <div
                                                        className="h-full bg-line-strong"
                                                        style={{ width: `${existingShareOfBar}%` }}
                                                    />
                                                )}
                                                {addedShareOfBar > 0 && (
                                                    <div
                                                        className="h-full bg-accent"
                                                        style={{ width: `${addedShareOfBar}%` }}
                                                    />
                                                )}
                                            </div>
                                        )}
                                    </div>
                                </Link>
                            );
                        })}
                    </div>
                )}
            </div>

            <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-line pt-3 text-[11.5px] text-soft">
                <div className="flex items-center gap-3.5">
                    <span className="inline-flex items-center gap-1.5">
                        <span className="size-2 rounded-sm bg-line-strong" />
                        Existing rows
                    </span>
                    <span className="inline-flex items-center gap-1.5">
                        <span className="size-2 rounded-sm bg-accent" />
                        Added in {windowLabel}
                    </span>
                </div>
                <span className="font-mono text-[11px] text-muted tabular-nums">
                    {totalBindings.toLocaleString()} {totalBindings === 1 ? 'binding' : 'bindings'} across{' '}
                    {totalResources} {totalResources === 1 ? 'resource' : 'resources'}
                </span>
            </div>
        </section>
    );
}
