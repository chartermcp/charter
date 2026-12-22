import type { DashboardKpis } from '../../../types/dashboard';

interface Props {
    kpis: DashboardKpis;
}

function recordsMeta(resourceCount: number): string {
    return `Across ${resourceCount.toLocaleString()} ${resourceCount === 1 ? 'resource' : 'resources'}`;
}

function tokenMeta(kpis: DashboardKpis['activeTokens']): string {
    if (kpis.nextExpiring) {
        return `Next: ${kpis.nextExpiring.name} expires ${kpis.nextExpiring.expiresOn}`;
    }
    if (kpis.total === 0) {
        return 'No active tokens';
    }
    return 'No tokens expire within 7 days';
}

export function KpiStrip({ kpis }: Props) {
    const { records, resources, auditEntries, activeTokens } = kpis;

    return (
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-4">
            <section className="flex flex-col justify-between gap-3.5 rounded-[14px] border border-line bg-surface px-[18px] py-4">
                <div className="flex min-h-[30px] items-start justify-between gap-2">
                    <span className="text-[11px] font-medium tracking-[0.06em] text-muted uppercase">Records</span>
                    <span className="shrink-0 font-mono text-[11.5px] font-medium text-muted tabular-nums">
                        +{records.addedInWindow.toLocaleString()} {records.deltaLabel}
                    </span>
                </div>
                <span className="text-[28px] leading-8 font-semibold tracking-[-0.03em] text-foreground tabular-nums">
                    {records.total.toLocaleString()}
                </span>
                <span className="text-[12.5px] leading-[18px] text-muted">{recordsMeta(records.resourceCount)}</span>
            </section>

            <section className="flex flex-col justify-between gap-3.5 rounded-[14px] border border-line bg-surface px-[18px] py-4">
                <div className="flex min-h-[30px] items-start justify-between gap-2">
                    <span className="text-[11px] font-medium tracking-[0.06em] text-muted uppercase">Resources</span>
                    <span className="shrink-0 font-mono text-[11.5px] font-medium text-muted tabular-nums">
                        {resources.fields.toLocaleString()} {resources.fields === 1 ? 'field' : 'fields'}
                    </span>
                </div>
                <span className="text-[28px] leading-8 font-semibold tracking-[-0.03em] text-foreground tabular-nums">
                    {resources.total.toLocaleString()}
                </span>
                <span className="text-[12.5px] leading-[18px] text-muted">{resources.fieldsMeta}</span>
            </section>

            <section className="flex flex-col justify-between gap-3.5 rounded-[14px] border border-line bg-surface px-[18px] py-4">
                <div className="flex min-h-[30px] items-start justify-between gap-2">
                    <span className="text-[11px] font-medium tracking-[0.06em] text-muted uppercase">
                        Audit entries
                    </span>
                    <span className="flex shrink-0 flex-col items-end">
                        <span className="font-mono text-[11.5px] leading-[15px] font-medium text-muted tabular-nums">
                            {auditEntries.today.toLocaleString()}
                        </span>
                        <span className="text-[11.5px] leading-[15px] text-muted">today</span>
                    </span>
                </div>
                <span className="text-[28px] leading-8 font-semibold tracking-[-0.03em] text-foreground tabular-nums">
                    {auditEntries.inWindow.toLocaleString()}
                </span>
                <span className="text-[12.5px] leading-[18px] text-muted">{auditEntries.meta}</span>
            </section>

            <section className="flex flex-col justify-between gap-3.5 rounded-[14px] border border-line bg-surface px-[18px] py-4">
                <div className="flex min-h-[30px] items-start justify-between gap-2">
                    <span className="text-[11px] font-medium tracking-[0.06em] text-muted uppercase">
                        Active tokens
                    </span>
                    {activeTokens.expiringSoon > 0 && (
                        <span className="shrink-0 rounded-[5px] bg-warning/12 px-[7px] py-0.5 font-mono text-[11.5px] leading-4 font-semibold text-warning tabular-nums">
                            {activeTokens.expiringSoon.toLocaleString()} expiring
                        </span>
                    )}
                </div>
                <span className="text-[28px] leading-8 font-semibold tracking-[-0.03em] text-foreground tabular-nums">
                    {activeTokens.total.toLocaleString()}
                </span>
                <span className="truncate text-[12.5px] leading-[18px] text-muted">{tokenMeta(activeTokens)}</span>
            </section>
        </div>
    );
}
