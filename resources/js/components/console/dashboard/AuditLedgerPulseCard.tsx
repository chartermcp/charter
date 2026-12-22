import { Link } from '@inertiajs/react';

import type { AuditLedgerPulseData } from '../../../types/dashboard';

interface Props {
    data: AuditLedgerPulseData;
}

const CATEGORY_COLOR = {
    schema: 'var(--accent)',
    access: 'var(--badge-post)',
    tokens: 'var(--warning)',
} as const;

export function AuditLedgerPulseCard({ data }: Props) {
    const { days } = data;
    const maxDayTotal = Math.max(1, ...days.map((day) => day.schema + day.access + day.tokens));

    const chartWidth = 1078;
    const chartHeight = 96;
    const barGap = 12;
    const barWidth = days.length > 0 ? (chartWidth - barGap * (days.length - 1)) / days.length : 66;
    const baselineY = chartHeight - 1;
    const usableHeight = 88;

    return (
        <section className="overflow-hidden rounded-[14px] border border-line bg-surface">
            <div className="flex items-start justify-between gap-3 border-b border-line px-5 py-3.5">
                <div className="flex min-w-0 flex-col gap-0.5">
                    <h2 className="text-[14px] leading-[21px] font-semibold tracking-[-0.015em] text-foreground">
                        Audit Ledger Pulse
                    </h2>
                    <p className="text-[12.5px] leading-[18.75px] text-muted">Control-plane mutations · last 14 days</p>
                </div>
                <Link
                    href="/console/ledger"
                    className="focus-ring shrink-0 rounded text-[12.5px] leading-[18px] font-medium text-accent-text hover:underline"
                >
                    View all →
                </Link>
            </div>

            <div className="flex items-center gap-4 px-5 pt-3.5">
                <span className="inline-flex items-center gap-1.5 text-[12px] leading-4 text-muted">
                    <span className="size-2 rounded-[2px]" style={{ backgroundColor: CATEGORY_COLOR.schema }} />
                    Schema
                </span>
                <span className="inline-flex items-center gap-1.5 text-[12px] leading-4 text-muted">
                    <span className="size-2 rounded-[2px]" style={{ backgroundColor: CATEGORY_COLOR.access }} />
                    Access
                </span>
                <span className="inline-flex items-center gap-1.5 text-[12px] leading-4 text-muted">
                    <span className="size-2 rounded-[2px]" style={{ backgroundColor: CATEGORY_COLOR.tokens }} />
                    Tokens
                </span>
            </div>

            <div className="mx-5 mt-3 mb-4 flex flex-col gap-2 rounded-[10px] bg-surface-subtle px-3 pt-3 pb-2.5">
                <svg
                    viewBox={`0 0 ${chartWidth} ${chartHeight}`}
                    className="h-24 w-full"
                    role="img"
                    aria-label="Daily audit ledger activity over the last 14 days"
                >
                    <line x1={0} y1={baselineY} x2={chartWidth} y2={baselineY} stroke="var(--line)" strokeWidth={1} />
                    {days.map((day, index) => {
                        const total = day.schema + day.access + day.tokens;
                        const x = index * (barWidth + barGap);

                        if (total === 0) {
                            return (
                                <rect
                                    key={day.date}
                                    x={x}
                                    y={baselineY - 3}
                                    width={barWidth}
                                    height={3}
                                    rx={1.5}
                                    fill="var(--line)"
                                >
                                    <title>{`${day.label}: 0 events`}</title>
                                </rect>
                            );
                        }

                        const totalHeight = Math.max(8, (total / maxDayTotal) * usableHeight);
                        const tokensH = (day.tokens / total) * totalHeight;
                        const accessH = (day.access / total) * totalHeight;
                        const schemaH = Math.max(0, totalHeight - tokensH - accessH);

                        const schemaY = baselineY - schemaH;
                        const accessY = schemaY - accessH;
                        const tokensY = accessY - tokensH;

                        return (
                            <g key={day.date}>
                                <title>
                                    {`${day.label}: ${total} events (${day.schema} schema, ${day.access} access, ${day.tokens} tokens)`}
                                </title>
                                {schemaH > 0 && (
                                    <rect
                                        x={x}
                                        y={schemaY}
                                        width={barWidth}
                                        height={schemaH}
                                        rx={1.5}
                                        fill={CATEGORY_COLOR.schema}
                                    />
                                )}
                                {accessH > 0 && (
                                    <rect
                                        x={x}
                                        y={accessY}
                                        width={barWidth}
                                        height={accessH}
                                        rx={1.5}
                                        fill={CATEGORY_COLOR.access}
                                    />
                                )}
                                {tokensH > 0 && (
                                    <rect
                                        x={x}
                                        y={tokensY}
                                        width={barWidth}
                                        height={tokensH}
                                        rx={1.5}
                                        fill={CATEGORY_COLOR.tokens}
                                    />
                                )}
                            </g>
                        );
                    })}
                </svg>

                {days.length >= 2 && (
                    <div className="flex items-center justify-between font-mono text-[11px] leading-[14px] text-faint">
                        <span>{days[0].label}</span>
                        <span>{days[Math.floor(days.length / 2)].label}</span>
                        <span>{days[days.length - 1].label}</span>
                    </div>
                )}
            </div>
        </section>
    );
}
