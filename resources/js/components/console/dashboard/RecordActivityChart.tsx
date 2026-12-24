import { router } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import type { DashboardWindow, RecordActivityData } from '../../../types/dashboard';

interface Props {
    window: DashboardWindow;
    data: RecordActivityData;
}

const WINDOWS: { value: DashboardWindow; label: string }[] = [
    { value: '24h', label: '24h' },
    { value: '7d', label: '7d' },
    { value: '30d', label: '30d' },
    { value: '90d', label: '90d' },
];

const SERIES_COLORS = ['var(--chart-1)', 'var(--chart-2)', 'var(--chart-3)', 'var(--chart-4)', 'var(--chart-5)'];

const VIEW_WIDTH = 1040;
const VIEW_HEIGHT = 200;
const PAD_LEFT = 40;
const PAD_TOP = 10;
const PAD_BOTTOM = 16;
const PLOT_HEIGHT = VIEW_HEIGHT - PAD_TOP - PAD_BOTTOM;

function niceCeiling(maxValue: number): number {
    const padded = Math.max(4, Math.ceil(maxValue * 1.2));
    const rawStep = Math.max(1, Math.ceil(padded / 4));
    const magnitude = 10 ** Math.floor(Math.log10(rawStep));
    const normalized = rawStep / magnitude;
    const nice =
        normalized <= 1
            ? 1
            : normalized <= 1.5
              ? 1.5
              : normalized <= 2
                ? 2
                : normalized <= 3
                  ? 3
                  : normalized <= 5
                    ? 5
                    : 10;
    return nice * magnitude * 4;
}

function seriesColor(index: number): string {
    return SERIES_COLORS[index % SERIES_COLORS.length] ?? SERIES_COLORS[0];
}

function visibleAxisLabelIndexes(count: number): Set<number> {
    const visible = new Set<number>();
    if (count <= 0) {
        return visible;
    }

    const maxLabels = count <= 8 ? count : count <= 31 ? 7 : 6;
    if (count <= maxLabels) {
        for (let index = 0; index < count; index += 1) {
            visible.add(index);
        }
        return visible;
    }

    for (let tick = 0; tick < maxLabels; tick += 1) {
        visible.add(Math.round((tick * (count - 1)) / (maxLabels - 1)));
    }
    return visible;
}

export function RecordActivityChart({ window: activeWindow, data }: Props) {
    const { series, buckets, subtitle, periodTotal } = data;
    const [activeIndex, setActiveIndex] = useState<number | null>(null);

    const maxTotal = Math.max(0, ...buckets.map((bucket) => bucket.total));
    const yMax = niceCeiling(maxTotal);
    const yTicks = [yMax, (yMax * 3) / 4, yMax / 2, yMax / 4, 0];
    const plotWidth = VIEW_WIDTH - PAD_LEFT;
    const columnWidth = buckets.length > 0 ? plotWidth / buckets.length : plotWidth;
    const barWidth = Math.min(56, Math.max(6, columnWidth * 0.4));
    const showTotals = buckets.length <= 14;
    const visibleLabels = visibleAxisLabelIndexes(buckets.length);
    const inspected = activeIndex !== null ? (buckets[activeIndex] ?? null) : null;

    const seriesTotals = useMemo(() => {
        const totals: Record<string, number> = {};
        for (const item of series) {
            totals[item.key] = buckets.reduce((sum, bucket) => sum + (bucket.series[item.key] ?? 0), 0);
        }
        return totals;
    }, [buckets, series]);

    const switchWindow = (nextWindow: DashboardWindow) => {
        if (nextWindow === activeWindow) {
            return;
        }
        router.get(
            '/console',
            { window: nextWindow },
            {
                preserveState: true,
                preserveScroll: true,
                replace: true,
            },
        );
    };

    const valueY = (value: number) => PAD_TOP + PLOT_HEIGHT - (value / yMax) * PLOT_HEIGHT;
    const columnX = (index: number) => PAD_LEFT + index * columnWidth;
    const barX = (index: number) => columnX(index) + (columnWidth - barWidth) / 2;

    return (
        <section className="overflow-hidden rounded-[14px] border border-line bg-surface">
            <div className="flex flex-wrap items-center justify-between gap-4 border-b border-line px-5 py-3">
                <div className="flex min-w-0 flex-col gap-0.5">
                    <h2 className="text-[14px] leading-[21px] font-semibold tracking-[-0.015em] text-foreground">
                        Records Created Over Time
                    </h2>
                    <p className="text-[12.5px] leading-[18.75px] text-muted">{subtitle}</p>
                </div>
                <div
                    role="tablist"
                    aria-label="Chart time range"
                    className="inline-flex items-center gap-0.5 rounded-[9px] border border-line bg-[var(--chart-range-bg)] p-[3px]"
                >
                    {WINDOWS.map((option) => {
                        const active = option.value === activeWindow;
                        return (
                            <button
                                key={option.value}
                                type="button"
                                role="tab"
                                aria-selected={active}
                                onClick={() => switchWindow(option.value)}
                                className={`focus-ring inline-flex h-7 items-center rounded-[6px] px-[11px] text-[13px] leading-4 ${
                                    active
                                        ? 'bg-[var(--chart-range-active)] font-semibold text-foreground shadow-[var(--chart-range-shadow)]'
                                        : 'font-medium text-faint hover:text-foreground'
                                }`}
                            >
                                {option.label}
                            </button>
                        );
                    })}
                </div>
            </div>

            <div className="flex flex-col gap-4 px-5 pt-4 pb-[18px]">
                <div className="flex flex-wrap items-center justify-between gap-5">
                    <div className="flex flex-wrap items-center gap-5">
                        {series.map((item, index) => (
                            <span key={item.key} className="inline-flex items-center gap-[7px]">
                                <span
                                    className="size-2 shrink-0 rounded-full"
                                    style={{ backgroundColor: seriesColor(index) }}
                                />
                                <span className="font-mono text-[12.5px] leading-[18px] font-medium text-soft">
                                    {item.label}
                                </span>
                                <span className="font-mono text-[12.5px] leading-[18px] text-muted tabular-nums">
                                    {(seriesTotals[item.key] ?? 0).toLocaleString()}
                                </span>
                            </span>
                        ))}
                    </div>
                    <span className="text-[12.5px] leading-[18.75px] text-muted tabular-nums">
                        {periodTotal.toLocaleString()} records created
                    </span>
                </div>

                {series.length === 0 ? (
                    <p className="py-10 text-center text-[13px] text-muted">No resources to chart yet.</p>
                ) : (
                    <div className="relative flex flex-col gap-2">
                        <svg
                            viewBox={`0 0 ${VIEW_WIDTH} ${VIEW_HEIGHT}`}
                            className="h-[200px] w-full select-none"
                            role="img"
                            aria-label="Records created over time by resource"
                            onMouseLeave={() => setActiveIndex(null)}
                        >
                            {buckets.map((bucket, index) => {
                                const isCurrent = index === buckets.length - 1;
                                const isActive = activeIndex === index;
                                if (!isCurrent && !isActive) {
                                    return null;
                                }
                                return (
                                    <rect
                                        key={`band-${bucket.key}`}
                                        x={columnX(index)}
                                        y={PAD_TOP}
                                        width={columnWidth}
                                        height={PLOT_HEIGHT}
                                        fill="var(--chart-today)"
                                    />
                                );
                            })}

                            {yTicks.map((tick) => {
                                const y = valueY(tick);
                                const isBaseline = tick === 0;
                                return (
                                    <g key={tick}>
                                        <line
                                            x1={PAD_LEFT}
                                            y1={y}
                                            x2={VIEW_WIDTH}
                                            y2={y}
                                            stroke={isBaseline ? 'var(--chart-axis)' : 'var(--chart-grid)'}
                                            strokeDasharray={isBaseline ? undefined : '3 3'}
                                            strokeWidth={1}
                                        />
                                        <text
                                            x={PAD_LEFT - 10}
                                            y={y + 4}
                                            textAnchor="end"
                                            fill="var(--text-muted)"
                                            className="font-mono text-[12px]"
                                        >
                                            {tick.toLocaleString()}
                                        </text>
                                    </g>
                                );
                            })}

                            {buckets.map((bucket, index) => {
                                let stacked = 0;
                                const x = barX(index);
                                return (
                                    <g
                                        key={bucket.key}
                                        onMouseEnter={() => setActiveIndex(index)}
                                        className="cursor-pointer"
                                    >
                                        <rect
                                            x={columnX(index)}
                                            y={PAD_TOP}
                                            width={columnWidth}
                                            height={PLOT_HEIGHT}
                                            fill="transparent"
                                        />
                                        {series.map((item, seriesIndex) => {
                                            const value = bucket.series[item.key] ?? 0;
                                            if (value <= 0) {
                                                return null;
                                            }
                                            const height = (value / yMax) * PLOT_HEIGHT;
                                            stacked += value;
                                            const y = valueY(stacked);
                                            return (
                                                <rect
                                                    key={`${bucket.key}-${item.key}`}
                                                    x={x}
                                                    y={y}
                                                    width={barWidth}
                                                    height={height}
                                                    fill={seriesColor(seriesIndex)}
                                                />
                                            );
                                        })}
                                        {showTotals && bucket.total > 0 && (
                                            <text
                                                x={x + barWidth / 2}
                                                y={valueY(bucket.total) - 8}
                                                textAnchor="middle"
                                                fill="var(--text-soft)"
                                                className="font-mono text-[12px] font-medium"
                                            >
                                                {bucket.total.toLocaleString()}
                                            </text>
                                        )}
                                    </g>
                                );
                            })}
                        </svg>

                        <div className="relative h-4 overflow-visible pl-10">
                            <div className="relative h-4">
                                {buckets.map((bucket, index) => {
                                    if (!visibleLabels.has(index)) {
                                        return null;
                                    }
                                    const lastIndex = buckets.length - 1;
                                    const isFirst = index === 0;
                                    const isLast = index === lastIndex;
                                    const left = lastIndex === 0 ? 0 : (index / lastIndex) * 100;
                                    return (
                                        <span
                                            key={bucket.key}
                                            className={`absolute top-0 font-mono text-[12px] leading-4 whitespace-nowrap text-muted ${
                                                isFirst ? 'left-0' : isLast ? 'right-0' : '-translate-x-1/2'
                                            }`}
                                            style={isFirst || isLast ? undefined : { left: `${left}%` }}
                                        >
                                            {bucket.label}
                                        </span>
                                    );
                                })}
                            </div>
                        </div>

                        {inspected && (
                            <div className="pointer-events-none absolute top-2 right-2 rounded-[10px] border border-line bg-surface px-3 py-2 shadow-[0_8px_24px_rgba(0,0,0,0.18)]">
                                <div className="flex items-center justify-between gap-4 text-[12px]">
                                    <span className="font-medium text-foreground">{inspected.tooltipLabel}</span>
                                    <span className="font-mono text-soft tabular-nums">
                                        {inspected.total.toLocaleString()} total
                                    </span>
                                </div>
                                <div className="mt-1.5 space-y-1">
                                    {series.map((item, index) => (
                                        <div
                                            key={item.key}
                                            className="flex items-center justify-between gap-4 text-[11.5px]"
                                        >
                                            <span className="inline-flex items-center gap-1.5 font-mono text-muted">
                                                <span
                                                    className="size-1.5 rounded-full"
                                                    style={{ backgroundColor: seriesColor(index) }}
                                                />
                                                {item.label}
                                            </span>
                                            <span className="font-mono font-medium text-foreground tabular-nums">
                                                {(inspected.series[item.key] ?? 0).toLocaleString()}
                                            </span>
                                        </div>
                                    ))}
                                </div>
                            </div>
                        )}
                    </div>
                )}
            </div>
        </section>
    );
}
