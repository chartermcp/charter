import { Link } from '@inertiajs/react';
import type { AuditLedgerPulseData, LedgerPulseEntry } from '../../../types/dashboard';

interface Props {
    data: AuditLedgerPulseData;
}

const CATEGORY_COLOR: Record<LedgerPulseEntry['category'], string> = {
    schema: 'var(--accent)',
    access: 'var(--badge-post)',
    tokens: 'var(--warning)',
};

const CATEGORY_DOT_CLASS: Record<LedgerPulseEntry['category'], string> = {
    schema: 'bg-accent',
    access: 'bg-[var(--badge-post)]',
    tokens: 'bg-warning',
};

export function AuditLedgerPulseCard({ data }: Props) {
    const { days, recent } = data;
    const maxDayTotal = Math.max(1, ...days.map((d) => d.schema + d.access + d.tokens));

    const chartWidth = 480;
    const chartHeight = 96;
    const barGap = 8;
    const barWidth = days.length > 0 ? (chartWidth - barGap * (days.length - 1)) / days.length : 24;

    return (
        <section className="flex flex-col justify-between rounded-xl border border-line bg-surface p-5 shadow-[0_1px_2px_rgba(0,0,0,0.03)]">
            <div>
                <div className="flex items-start justify-between gap-2">
                    <div>
                        <h2 className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">
                            Audit Ledger Pulse
                        </h2>
                        <p className="mt-0.5 text-[12px] text-soft">Control-plane mutations · last 14 days</p>
                    </div>
                    <Link
                        href="/console/ledger"
                        className="focus-ring shrink-0 rounded text-[12px] font-medium text-accent-text hover:underline"
                    >
                        View all →
                    </Link>
                </div>

                {/* Legend */}
                <div className="mt-3 flex flex-wrap items-center gap-4 text-[11.5px] text-muted">
                    <span className="inline-flex items-center gap-1.5">
                        <span className="size-2 rounded-sm" style={{ backgroundColor: CATEGORY_COLOR.schema }} />
                        Schema
                    </span>
                    <span className="inline-flex items-center gap-1.5">
                        <span className="size-2 rounded-sm" style={{ backgroundColor: CATEGORY_COLOR.access }} />
                        Access
                    </span>
                    <span className="inline-flex items-center gap-1.5">
                        <span className="size-2 rounded-sm" style={{ backgroundColor: CATEGORY_COLOR.tokens }} />
                        Tokens
                    </span>
                </div>

                {/* 14-day stacked column chart */}
                <div className="mt-3 rounded-lg bg-surface-subtle/50 px-3 pt-3 pb-2">
                    <svg
                        viewBox={`0 0 ${chartWidth} ${chartHeight}`}
                        className="h-[88px] w-full overflow-visible"
                        role="img"
                        aria-label="Daily audit ledger activity over the last 14 days"
                    >
                        <line
                            x1={0}
                            y1={chartHeight - 1}
                            x2={chartWidth}
                            y2={chartHeight - 1}
                            stroke="var(--line)"
                            strokeWidth={1}
                        />
                        {days.map((day, index) => {
                            const total = day.schema + day.access + day.tokens;
                            const x = index * (barWidth + barGap);
                            const usableHeight = chartHeight - 8;

                            if (total === 0) {
                                return (
                                    <rect
                                        key={day.date}
                                        x={x}
                                        y={chartHeight - 4}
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

                            const schemaY = chartHeight - 1 - schemaH;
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
                        <div className="mt-1.5 flex items-center justify-between font-mono text-[10px] text-faint">
                            <span>{days[0].label}</span>
                            <span>{days[Math.floor(days.length / 2)].label}</span>
                            <span>{days[days.length - 1].label}</span>
                        </div>
                    )}
                </div>
            </div>

            {/* Recent control-plane ledger entries */}
            <div className="mt-4 border-t border-line pt-2">
                {recent.length === 0 ? (
                    <p className="py-4 text-center text-[12px] text-soft">
                        No control-plane ledger entries recorded yet.
                    </p>
                ) : (
                    <ul className="divide-y divide-line/60">
                        {recent.map((entry) => (
                            <li
                                key={entry.id}
                                className="grid grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-3 py-2 text-[12px]"
                            >
                                <div className="flex min-w-0 items-center gap-2">
                                    <span
                                        className={`size-1.5 shrink-0 rounded-full ${CATEGORY_DOT_CLASS[entry.category]}`}
                                    />
                                    <span className="shrink-0 font-mono text-[11.5px] font-medium text-foreground">
                                        {entry.action}
                                    </span>
                                    <span className="truncate text-[11.5px] text-soft">{entry.objectLabel}</span>
                                </div>

                                <span className="rounded bg-surface-subtle px-1.5 py-0.5 font-mono text-[10.5px] text-muted">
                                    {entry.source}
                                </span>

                                <time
                                    dateTime={entry.occurredAt}
                                    className="w-14 text-right font-mono text-[11px] text-faint tabular-nums"
                                >
                                    {entry.relativeTime}
                                </time>
                            </li>
                        ))}
                    </ul>
                )}
            </div>
        </section>
    );
}
