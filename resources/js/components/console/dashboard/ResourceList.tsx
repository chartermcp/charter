import { Link } from '@inertiajs/react';

import type { DashboardResource, DashboardTotals } from '../../../types/dashboard';
import { StatusPill, type StatusTone } from '../StatusPill';

interface Props {
    resources: DashboardResource[];
    totals: DashboardTotals;
}

interface ResourceStatus {
    label: string;
    tone: StatusTone;
}

function unusualStatuses(resource: DashboardResource): ResourceStatus[] {
    const statuses: ResourceStatus[] = [];

    if (!resource.provisioned) {
        statuses.push({ label: 'Not ready', tone: 'warning' });
    }
    if (!resource.enabled) {
        statuses.push({ label: 'Disabled', tone: 'disabled' });
    }
    if (resource.readOnly) {
        statuses.push({ label: 'Read-only', tone: 'readonly' });
    }
    if (resource.allowAnonymousAccess) {
        statuses.push({ label: 'Anonymous access', tone: 'neutral' });
    }

    return statuses;
}

function plural(count: number, singular: string, pluralForm: string): string {
    return `${count.toLocaleString()} ${count === 1 ? singular : pluralForm}`;
}

export function ResourceList({ resources, totals }: Props) {
    return (
        <section className="overflow-hidden rounded-[14px] border border-line bg-surface">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-5 py-3.5">
                <h2 className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">
                    Resources · {totals.resources.toLocaleString()}
                </h2>
                <p className="text-[12.5px] text-muted tabular-nums">
                    {plural(totals.records, 'record', 'records')} ·{' '}
                    {plural(totals.activeTokens, 'active token', 'active tokens')}
                </p>
            </div>

            <ul className="divide-y divide-line">
                {resources.map((resource) => (
                    <li key={resource.name}>
                        <Link
                            href={resource.href}
                            className="focus-ring grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 px-5 py-3 transition-colors hover:bg-surface-subtle sm:grid-cols-[minmax(0,1fr)_9rem_minmax(0,1fr)]"
                        >
                            <span className="truncate font-mono text-[13px] font-medium text-foreground">
                                {resource.name}
                            </span>
                            <span className="text-right font-mono text-[12.5px] text-muted tabular-nums sm:text-left">
                                {plural(resource.recordCount, 'record', 'records')}
                            </span>
                            <span className="col-span-2 flex flex-wrap justify-start gap-1.5 sm:col-span-1 sm:justify-end">
                                {unusualStatuses(resource).map((status) => (
                                    <StatusPill key={status.label} label={status.label} tone={status.tone} />
                                ))}
                            </span>
                        </Link>
                    </li>
                ))}
            </ul>
        </section>
    );
}
