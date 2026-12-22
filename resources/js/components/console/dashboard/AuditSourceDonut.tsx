import { Link } from '@inertiajs/react';

import type { AuditSourceSlice, DashboardWindow } from '../../../types/dashboard';

interface Props {
    total: number;
    slices: AuditSourceSlice[];
    window: DashboardWindow;
}

const SOURCE_COLORS: Record<AuditSourceSlice['source'], string> = {
    console: 'var(--accent)',
    mcp: 'var(--badge-post)',
    cli: 'var(--warning)',
    api: 'var(--text-faint)',
};

const WINDOW_LABELS: Record<DashboardWindow, string> = {
    '24h': 'last 24 hours',
    '7d': 'last 7 days',
    '30d': 'last 30 days',
    '90d': 'last 90 days',
};

export function AuditSourceDonut({ total, slices, window }: Props) {
    const size = 148;
    const strokeWidth = 17;
    const radius = (size - strokeWidth) / 2;
    const circumference = 2 * Math.PI * radius;

    let offsetAccumulator = 0;
    const activeSlices = slices.filter((slice) => slice.count > 0);
    const gapDegrees = activeSlices.length > 1 ? 3 : 0;
    const gapLength = (gapDegrees / 360) * circumference;

    return (
        <section className="flex flex-col overflow-hidden rounded-[14px] border border-line bg-surface">
            <div className="flex items-start justify-between gap-3 border-b border-line px-5 py-3.5">
                <div className="flex min-w-0 flex-col gap-0.5">
                    <h2 className="text-[14px] leading-[21px] font-semibold tracking-[-0.015em] text-foreground">
                        Audit Events by Source
                    </h2>
                    <p className="text-[12.5px] leading-[18.75px] text-muted">
                        Control-plane writes · {WINDOW_LABELS[window]}
                    </p>
                </div>
                <Link
                    href="/console/ledger"
                    className="focus-ring shrink-0 rounded text-[12.5px] leading-[18px] font-medium text-accent-text hover:underline"
                >
                    Ledger →
                </Link>
            </div>

            <div className="flex items-center justify-center pt-5 pb-2">
                <div className="relative flex items-center justify-center">
                    <svg
                        width={size}
                        height={size}
                        viewBox={`0 0 ${size} ${size}`}
                        role="img"
                        aria-label={`Audit events by source: ${total} total events`}
                    >
                        <circle
                            cx={size / 2}
                            cy={size / 2}
                            r={radius}
                            fill="none"
                            stroke="var(--surface-subtle)"
                            strokeWidth={strokeWidth}
                        />

                        {total > 0 &&
                            activeSlices.map((slice) => {
                                const fraction = slice.count / total;
                                const rawLength = fraction * circumference;
                                const segmentLength = Math.max(2, rawLength - gapLength);
                                const dashOffset = -offsetAccumulator;
                                offsetAccumulator += rawLength;

                                return (
                                    <circle
                                        key={slice.source}
                                        cx={size / 2}
                                        cy={size / 2}
                                        r={radius}
                                        fill="none"
                                        stroke={SOURCE_COLORS[slice.source]}
                                        strokeWidth={strokeWidth}
                                        strokeDasharray={`${segmentLength} ${circumference - segmentLength}`}
                                        strokeDashoffset={dashOffset}
                                        strokeLinecap="butt"
                                        transform={`rotate(-90 ${size / 2} ${size / 2})`}
                                    />
                                );
                            })}
                    </svg>

                    <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center text-center">
                        <span className="text-[22px] leading-none font-semibold tracking-[-0.03em] text-foreground tabular-nums">
                            {total.toLocaleString()}
                        </span>
                        <span className="mt-1 text-[10.5px] font-medium tracking-[0.05em] text-muted uppercase">
                            events
                        </span>
                    </div>
                </div>
            </div>

            <div className="flex flex-col px-5 pt-1 pb-3">
                {slices.map((slice) => (
                    <div key={slice.source} className="flex items-center gap-3 border-t border-line py-2">
                        <span
                            className="size-2 shrink-0 rounded-full"
                            style={{ backgroundColor: SOURCE_COLORS[slice.source] }}
                        />
                        <span className="min-w-0 grow truncate font-mono text-[12.5px] leading-[18px] font-medium text-soft">
                            {slice.label}
                        </span>
                        {slice.topAction && (
                            <span className="hidden truncate font-mono text-[11.5px] leading-4 text-faint sm:inline">
                                {slice.topAction}
                            </span>
                        )}
                        <span className="w-6 shrink-0 text-right font-mono text-[12.5px] leading-[18px] font-medium text-foreground tabular-nums">
                            {slice.count.toLocaleString()}
                        </span>
                        <span className="w-8 shrink-0 text-right font-mono text-[11.5px] leading-4 text-muted tabular-nums">
                            {slice.percentage}%
                        </span>
                    </div>
                ))}
            </div>
        </section>
    );
}
