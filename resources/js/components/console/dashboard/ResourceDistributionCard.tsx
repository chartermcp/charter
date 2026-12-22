import { Link } from '@inertiajs/react';

import type { DashboardWindow, ResourceDistributionData } from '../../../types/dashboard';

interface Props {
    data: ResourceDistributionData;
    window: DashboardWindow;
}

export function ResourceDistributionCard({ data, window }: Props) {
    const { items, totalBindings, totalResources } = data;
    const maxRecords = Math.max(1, ...items.map((item) => item.totalRecords));

    return (
        <section className="flex flex-col justify-between overflow-hidden rounded-[14px] border border-line bg-surface">
            <div>
                <div className="flex items-start justify-between gap-3 border-b border-line px-5 py-3.5">
                    <div className="flex min-w-0 flex-col gap-0.5">
                        <h2 className="text-[14px] leading-[21px] font-semibold tracking-[-0.015em] text-foreground">
                            Resources & Record Distribution
                        </h2>
                        <p className="text-[12.5px] leading-[18.75px] text-muted">
                            Live rows per resource · existing vs. added ({window})
                        </p>
                    </div>
                    <Link
                        href="/console/fields"
                        className="focus-ring shrink-0 rounded text-[12.5px] leading-[18px] font-medium text-accent-text hover:underline"
                    >
                        Schema →
                    </Link>
                </div>

                {items.length === 0 ? (
                    <p className="px-5 py-10 text-center text-[13px] text-muted">No resources to chart yet.</p>
                ) : (
                    <div className="flex flex-col gap-3.5 px-5 pt-4 pb-2">
                        {items.map((item) => {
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
                                    className="focus-ring group flex flex-col gap-1.5 rounded-lg"
                                >
                                    <div className="flex items-center gap-3">
                                        <span className="min-w-0 grow truncate font-mono text-[12.5px] leading-[18px] font-medium text-soft group-hover:text-accent-text">
                                            {item.name}
                                        </span>
                                        <span className="font-mono text-[11.5px] leading-4 text-faint">
                                            {item.fieldBindings.toLocaleString()}{' '}
                                            {item.fieldBindings === 1 ? 'field' : 'fields'}
                                        </span>
                                        <span className="w-9 shrink-0 text-right font-mono text-[12.5px] leading-[18px] font-medium text-foreground tabular-nums">
                                            {item.totalRecords.toLocaleString()}
                                        </span>
                                        <span className="w-9 shrink-0 text-right font-mono text-[11.5px] leading-4 text-accent-text tabular-nums">
                                            {item.addedInWindow > 0 ? `+${item.addedInWindow.toLocaleString()}` : '—'}
                                        </span>
                                    </div>
                                    <div className="h-1.5 w-full overflow-hidden rounded-full bg-surface-subtle">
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

            <div className="flex flex-wrap items-center justify-between gap-3 border-t border-line px-5 py-3">
                <div className="flex items-center gap-3.5">
                    <span className="inline-flex items-center gap-1.5 text-[11.5px] leading-4 text-muted">
                        <span className="size-2 rounded-[2px] bg-line-strong" />
                        Existing rows
                    </span>
                    <span className="inline-flex items-center gap-1.5 text-[11.5px] leading-4 text-muted">
                        <span className="size-2 rounded-[2px] bg-accent" />
                        Added in {window}
                    </span>
                </div>
                <span className="font-mono text-[11.5px] leading-4 text-faint tabular-nums">
                    {totalBindings.toLocaleString()} {totalBindings === 1 ? 'binding' : 'bindings'} across{' '}
                    {totalResources.toLocaleString()} {totalResources === 1 ? 'resource' : 'resources'}
                </span>
            </div>
        </section>
    );
}
