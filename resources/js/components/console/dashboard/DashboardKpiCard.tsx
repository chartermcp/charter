import type { ReactNode } from 'react';

export type KpiTone = 'accent' | 'neutral' | 'success' | 'warning' | 'danger';

interface DashboardKpiCardProps {
    label: string;
    value: string;
    badge?: {
        label: string;
        tone?: KpiTone;
    };
    meta: string;
    visual?: ReactNode;
}

const BADGE_CLASSES: Record<KpiTone, string> = {
    accent: 'bg-accent/10 text-accent-text',
    neutral: 'bg-surface-subtle text-muted',
    success: 'bg-success/10 text-success',
    warning: 'bg-warning/10 text-warning',
    danger: 'bg-danger/10 text-danger',
};

export function DashboardKpiCard({ label, value, badge, meta, visual }: DashboardKpiCardProps) {
    return (
        <section className="flex flex-col justify-between gap-2.5 rounded-xl border border-line bg-surface p-4 shadow-[0_1px_2px_rgba(0,0,0,0.03)]">
            <div className="flex items-center justify-between gap-2">
                <span className="text-[11px] font-medium uppercase tracking-[0.06em] text-soft">{label}</span>
                {badge && (
                    <span
                        className={`inline-flex items-center rounded-full px-2 py-0.5 font-mono text-[11px] font-medium tabular-nums ${BADGE_CLASSES[badge.tone ?? 'neutral']}`}
                    >
                        {badge.label}
                    </span>
                )}
            </div>

            <div className="flex items-end justify-between gap-3">
                <span className="text-[28px] font-semibold leading-none tracking-[-0.03em] text-foreground tabular-nums">
                    {value}
                </span>
                {visual && <div className="shrink-0">{visual}</div>}
            </div>

            <p className="truncate text-[12px] text-soft">{meta}</p>
        </section>
    );
}

interface MiniBarSparklineProps {
    values: number[];
    ariaLabel: string;
}

export function MiniBarSparkline({ values, ariaLabel }: MiniBarSparklineProps) {
    const safeValues = values.length > 0 ? values : [0, 0, 0, 0, 0, 0, 0];
    const max = Math.max(...safeValues, 1);
    const barCount = safeValues.length;
    const width = 76;
    const height = 28;
    const gap = 3;
    const barWidth = Math.max(4, (width - gap * (barCount - 1)) / barCount);

    return (
        <svg
            width={width}
            height={height}
            viewBox={`0 0 ${width} ${height}`}
            role="img"
            aria-label={ariaLabel}
            className="overflow-visible"
        >
            {safeValues.map((value, index) => {
                const isLast = index === barCount - 1;
                const barHeight = value > 0 ? Math.max(4, Math.round((value / max) * (height - 2))) : 2;
                const x = index * (barWidth + gap);
                const y = height - barHeight;

                return (
                    <rect
                        key={index}
                        x={x}
                        y={y}
                        width={barWidth}
                        height={barHeight}
                        rx={1.5}
                        fill={isLast ? 'var(--accent)' : 'var(--line-strong)'}
                        fillOpacity={value === 0 ? 0.45 : isLast ? 1 : 0.7}
                    />
                );
            })}
        </svg>
    );
}

interface MiniAreaSparklineProps {
    values: number[];
    ariaLabel: string;
    tone?: 'accent' | 'blue';
}

export function MiniAreaSparkline({ values, ariaLabel, tone = 'accent' }: MiniAreaSparklineProps) {
    const safeValues = values.length >= 2 ? values : [0, values[0] ?? 0];
    const max = Math.max(...safeValues, 1);
    const width = 76;
    const height = 28;
    const padY = 3;
    const usableHeight = height - padY * 2;
    const strokeColor = tone === 'blue' ? 'var(--badge-post)' : 'var(--accent)';

    const points = safeValues.map((value, index) => {
        const x = (index / (safeValues.length - 1)) * width;
        const y = height - padY - (value / max) * usableHeight;
        return { x, y };
    });

    const linePath = points
        .map((point, index) => `${index === 0 ? 'M' : 'L'} ${point.x.toFixed(1)} ${point.y.toFixed(1)}`)
        .join(' ');
    const areaPath = `${linePath} L ${width} ${height} L 0 ${height} Z`;
    const last = points[points.length - 1];

    return (
        <svg
            width={width}
            height={height}
            viewBox={`0 0 ${width} ${height}`}
            role="img"
            aria-label={ariaLabel}
            className="overflow-visible"
        >
            <path d={areaPath} fill={strokeColor} fillOpacity={0.14} />
            <path
                d={linePath}
                fill="none"
                stroke={strokeColor}
                strokeWidth={1.75}
                strokeLinecap="round"
                strokeLinejoin="round"
            />
            {last && <circle cx={last.x} cy={last.y} r={2.5} fill={strokeColor} />}
        </svg>
    );
}

interface SchemaBlocksProps {
    provisioned: number;
    unprovisioned: number;
}

export function SchemaBlocks({ provisioned, unprovisioned }: SchemaBlocksProps) {
    const total = Math.max(1, Math.min(8, provisioned + unprovisioned));
    const liveCount = Math.min(total, provisioned);
    const pendingCount = Math.min(total - liveCount, unprovisioned);
    const emptyCount = Math.max(0, 6 - (liveCount + pendingCount));

    return (
        <div
            className="flex items-end gap-1 pb-0.5"
            aria-label={`${provisioned} provisioned, ${unprovisioned} pending`}
        >
            {Array.from({ length: liveCount }).map((_, idx) => (
                <span key={`live-${idx}`} className="h-5 w-2 rounded-[2px] bg-accent/85" />
            ))}
            {Array.from({ length: pendingCount }).map((_, idx) => (
                <span key={`pending-${idx}`} className="h-3.5 w-2 rounded-[2px] bg-warning/75" />
            ))}
            {Array.from({ length: emptyCount }).map((_, idx) => (
                <span key={`empty-${idx}`} className="h-2.5 w-2 rounded-[2px] bg-line" />
            ))}
        </div>
    );
}

interface TokenHealthPipsProps {
    active: number;
    expiringSoon: number;
    inactive: number;
}

export function TokenHealthPips({ active, expiringSoon, inactive }: TokenHealthPipsProps) {
    const total = active + expiringSoon + inactive;
    if (total === 0) {
        return (
            <div className="flex items-center gap-1 pb-1" aria-label="No tokens issued">
                {Array.from({ length: 5 }).map((_, idx) => (
                    <span key={idx} className="size-2 rounded-full bg-line" />
                ))}
            </div>
        );
    }

    const healthy = Math.max(0, active - expiringSoon);
    const slots = 6;
    const scale = (n: number) => (n > 0 ? Math.max(1, Math.round((n / total) * slots)) : 0);

    let expiringPips = scale(expiringSoon);
    let healthyPips = scale(healthy);
    let inactivePips = scale(inactive);

    while (healthyPips + expiringPips + inactivePips > slots) {
        if (healthyPips >= expiringPips && healthyPips >= inactivePips && healthyPips > 1) {
            healthyPips -= 1;
        } else if (inactivePips > 1) {
            inactivePips -= 1;
        } else if (expiringPips > 1) {
            expiringPips -= 1;
        } else {
            break;
        }
    }

    const padPips = Math.max(0, slots - (healthyPips + expiringPips + inactivePips));

    return (
        <div
            className="flex items-center gap-1.5 pb-1"
            aria-label={`${healthy} healthy, ${expiringSoon} expiring soon, ${inactive} expired or revoked`}
        >
            {Array.from({ length: healthyPips }).map((_, idx) => (
                <span key={`h-${idx}`} className="size-2.5 rounded-full bg-success" />
            ))}
            {Array.from({ length: expiringPips }).map((_, idx) => (
                <span key={`e-${idx}`} className="size-2.5 rounded-full bg-warning" />
            ))}
            {Array.from({ length: inactivePips }).map((_, idx) => (
                <span key={`i-${idx}`} className="size-2.5 rounded-full bg-line-strong" />
            ))}
            {Array.from({ length: padPips }).map((_, idx) => (
                <span key={`p-${idx}`} className="size-2.5 rounded-full bg-line" />
            ))}
        </div>
    );
}
