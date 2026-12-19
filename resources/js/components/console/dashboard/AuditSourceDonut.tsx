import { Link } from '@inertiajs/react';
import type { AuditSourceSlice } from '../../../types/dashboard';

interface Props {
    total: number;
    slices: AuditSourceSlice[];
    windowLabel: string;
}

const SOURCE_COLORS: Record<AuditSourceSlice['source'], string> = {
    console: 'var(--accent)',
    mcp: 'var(--badge-post)',
    cli: 'var(--warning)',
    api: 'var(--text-faint)',
};

export function AuditSourceDonut({ total, slices, windowLabel }: Props) {
    const size = 148;
    const strokeWidth = 17;
    const radius = (size - strokeWidth) / 2;
    const circumference = 2 * Math.PI * radius;

    let offsetAccumulator = 0;
    const activeSlices = slices.filter((slice) => slice.count > 0);
    const gapDegrees = activeSlices.length > 1 ? 3 : 0;
    const gapLength = (gapDegrees / 360) * circumference;

    return (
        <section className="flex flex-col justify-between rounded-xl border border-line bg-surface p-5 shadow-[0_1px_2px_rgba(0,0,0,0.03)]">
            <div className="flex items-start justify-between gap-2">
                <div>
                    <h2 className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">
                        Audit Events by Source
                    </h2>
                    <p className="mt-0.5 text-[12px] text-soft">Control-plane writes · {windowLabel}</p>
                </div>
                <Link
                    href="/console/ledger"
                    className="focus-ring shrink-0 rounded text-[12px] font-medium text-accent-text hover:underline"
                >
                    Ledger →
                </Link>
            </div>

            <div className="my-4 flex items-center justify-center">
                <div className="relative flex items-center justify-center">
                    <svg
                        width={size}
                        height={size}
                        viewBox={`0 0 ${size} ${size}`}
                        role="img"
                        aria-label={`Audit events by source: ${total} total events`}
                    >
                        {/* Base track */}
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
                        <span className="text-[22px] font-semibold leading-none tracking-[-0.03em] text-foreground tabular-nums">
                            {total.toLocaleString()}
                        </span>
                        <span className="mt-1 text-[10.5px] font-medium uppercase tracking-[0.05em] text-soft">
                            events
                        </span>
                    </div>
                </div>
            </div>

            <div className="divide-y divide-line/60 border-t border-line pt-1">
                {slices.map((slice) => (
                    <div
                        key={slice.source}
                        className="grid grid-cols-[1fr_auto_auto] items-center gap-3 py-1.5 text-[12px]"
                    >
                        <div className="flex min-w-0 items-center gap-2">
                            <span
                                className="size-2 shrink-0 rounded-full"
                                style={{ backgroundColor: SOURCE_COLORS[slice.source] }}
                            />
                            <span className="truncate font-mono text-[12px] text-foreground">{slice.label}</span>
                            {slice.topAction && (
                                <span className="hidden truncate font-mono text-[10.5px] text-faint sm:inline">
                                    {slice.topAction}
                                </span>
                            )}
                        </div>
                        <span className="font-mono text-[12px] font-medium text-foreground tabular-nums">
                            {slice.count.toLocaleString()}
                        </span>
                        <span className="w-9 text-right font-mono text-[11px] text-soft tabular-nums">
                            {slice.percentage}%
                        </span>
                    </div>
                ))}
            </div>
        </section>
    );
}
