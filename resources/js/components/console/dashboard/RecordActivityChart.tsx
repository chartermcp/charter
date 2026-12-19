import { useId, useState } from 'react';
import type { ActivitySeriesMeta, RecordActivityData } from '../../../types/dashboard';

interface Props {
    data: RecordActivityData;
}

const SERIES_COLOR: Record<ActivitySeriesMeta['tone'], string> = {
    accent: 'var(--accent)',
    blue: 'var(--badge-post)',
    muted: 'var(--text-faint)',
};

function niceCeiling(maxValue: number): number {
    if (maxValue <= 4) return 4;
    const magnitude = 10 ** Math.floor(Math.log10(maxValue));
    const normalized = maxValue / magnitude;
    if (normalized <= 1.2) return Math.ceil(1.2 * magnitude);
    if (normalized <= 2) return 2 * magnitude;
    if (normalized <= 4) return 4 * magnitude;
    if (normalized <= 5) return 5 * magnitude;
    if (normalized <= 8) return 8 * magnitude;
    return 10 * magnitude;
}

function buildSmoothPath(points: { x: number; y: number }[]): string {
    if (points.length === 0) return '';
    if (points.length === 1) return `M ${points[0].x.toFixed(1)} ${points[0].y.toFixed(1)}`;

    let d = `M ${points[0].x.toFixed(1)} ${points[0].y.toFixed(1)}`;
    for (let i = 0; i < points.length - 1; i++) {
        const current = points[i];
        const next = points[i + 1];
        const controlX = ((current.x + next.x) / 2).toFixed(1);
        d += ` C ${controlX} ${current.y.toFixed(1)}, ${controlX} ${next.y.toFixed(1)}, ${next.x.toFixed(1)} ${next.y.toFixed(1)}`;
    }
    return d;
}

function formatCompact(value: number): string {
    if (value >= 1000) {
        return `${(value / 1000).toFixed(value % 1000 === 0 ? 0 : 1)}k`;
    }
    return value.toLocaleString();
}

export function RecordActivityChart({ data }: Props) {
    const gradientId = useId();
    const { series, buckets, subtitle } = data;
    const [activeIndex, setActiveIndex] = useState<number | null>(null);

    const hasRecords = buckets.some((b) => b.total > 0);
    const maxSeriesValue = Math.max(
        1,
        ...buckets.flatMap((bucket) => series.map((item) => bucket.series[item.key] ?? 0)),
    );
    const yMax = niceCeiling(maxSeriesValue);
    const yTicks = [yMax, Math.round((yMax * 3) / 4), Math.round(yMax / 2), Math.round(yMax / 4), 0];

    const viewWidth = 680;
    const viewHeight = 236;
    const padLeft = 36;
    const padRight = 14;
    const padTop = 12;
    const padBottom = 28;
    const plotWidth = viewWidth - padLeft - padRight;
    const plotHeight = viewHeight - padTop - padBottom;

    const bucketX = (index: number) => {
        if (buckets.length <= 1) return padLeft + plotWidth / 2;
        return padLeft + (index / (buckets.length - 1)) * plotWidth;
    };

    const valueY = (value: number) => padTop + plotHeight - (value / yMax) * plotHeight;

    const xLabelStep = buckets.length > 10 ? Math.ceil(buckets.length / 7) : 1;
    const inspectedBucket = activeIndex !== null ? (buckets[activeIndex] ?? null) : null;

    return (
        <section className="flex flex-col rounded-xl border border-line bg-surface p-5 shadow-[0_1px_2px_rgba(0,0,0,0.03)]">
            <div className="flex flex-wrap items-start justify-between gap-3">
                <div>
                    <h2 className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">
                        Record Activity Over Time
                    </h2>
                    <p className="mt-0.5 text-[12px] text-soft">{subtitle}</p>
                </div>

                {series.length > 0 && (
                    <div className="flex flex-wrap items-center gap-3.5 text-[11.5px] text-muted">
                        {series.map((item) => (
                            <span key={item.key} className="inline-flex items-center gap-1.5 font-mono">
                                <span
                                    className="size-2 rounded-full"
                                    style={{ backgroundColor: SERIES_COLOR[item.tone] }}
                                />
                                {item.label}
                            </span>
                        ))}
                    </div>
                )}
            </div>

            {!hasRecords && series.length === 0 ? (
                <div className="mt-4 flex h-[236px] flex-col items-center justify-center rounded-lg border border-dashed border-line bg-surface-subtle/50 px-6 text-center">
                    <p className="text-[13px] font-medium text-foreground">No resource activity yet</p>
                    <p className="mt-1 max-w-xs text-[12px] text-soft">
                        Provision a resource and insert records via the API, MCP, or console to populate the time
                        series.
                    </p>
                </div>
            ) : (
                <div className="relative mt-4">
                    <svg
                        viewBox={`0 0 ${viewWidth} ${viewHeight}`}
                        className="h-[236px] w-full select-none overflow-visible"
                        role="img"
                        aria-label="Record activity over time chart"
                        onMouseLeave={() => setActiveIndex(null)}
                    >
                        <defs>
                            <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
                                <stop offset="0%" stopColor="var(--accent)" stopOpacity={0.22} />
                                <stop offset="100%" stopColor="var(--accent)" stopOpacity={0.0} />
                            </linearGradient>
                        </defs>

                        {/* Horizontal grid lines + Y-axis labels */}
                        {yTicks.map((tick, idx) => {
                            const y = valueY(tick);
                            return (
                                <g key={`${tick}-${idx}`}>
                                    <line
                                        x1={padLeft}
                                        y1={y}
                                        x2={viewWidth - padRight}
                                        y2={y}
                                        stroke="var(--line)"
                                        strokeDasharray={tick === 0 ? undefined : '2 3'}
                                        strokeWidth={1}
                                    />
                                    <text
                                        x={padLeft - 8}
                                        y={y + 3.5}
                                        textAnchor="end"
                                        fill="var(--text-faint)"
                                        className="font-mono text-[10px]"
                                    >
                                        {formatCompact(tick)}
                                    </text>
                                </g>
                            );
                        })}

                        {/* Series paths (render muted -> blue -> accent so primary line sits on top) */}
                        {[...series].reverse().map((item) => {
                            const color = SERIES_COLOR[item.tone];
                            const points = buckets.map((bucket, index) => ({
                                x: bucketX(index),
                                y: valueY(bucket.series[item.key] ?? 0),
                            }));
                            const linePath = buildSmoothPath(points);
                            const isPrimary = item.tone === 'accent';
                            const areaPath =
                                isPrimary && points.length >= 2
                                    ? `${linePath} L ${points[points.length - 1].x.toFixed(1)} ${(padTop + plotHeight).toFixed(1)} L ${points[0].x.toFixed(1)} ${(padTop + plotHeight).toFixed(1)} Z`
                                    : null;

                            return (
                                <g key={item.key}>
                                    {areaPath && <path d={areaPath} fill={`url(#${gradientId})`} />}
                                    <path
                                        d={linePath}
                                        fill="none"
                                        stroke={color}
                                        strokeWidth={isPrimary ? 2.1 : 1.75}
                                        strokeDasharray={item.tone === 'muted' ? '4 3' : undefined}
                                        strokeLinecap="round"
                                        strokeLinejoin="round"
                                    />
                                </g>
                            );
                        })}

                        {/* Active crosshair + focus dots */}
                        {activeIndex !== null && buckets[activeIndex] && (
                            <g>
                                <line
                                    x1={bucketX(activeIndex)}
                                    y1={padTop}
                                    x2={bucketX(activeIndex)}
                                    y2={padTop + plotHeight}
                                    stroke="var(--line-strong)"
                                    strokeWidth={1}
                                    strokeDasharray="3 3"
                                />
                                {series.map((item) => {
                                    const val = buckets[activeIndex].series[item.key] ?? 0;
                                    return (
                                        <circle
                                            key={item.key}
                                            cx={bucketX(activeIndex)}
                                            cy={valueY(val)}
                                            r={4}
                                            fill="var(--surface)"
                                            stroke={SERIES_COLOR[item.tone]}
                                            strokeWidth={2}
                                        />
                                    );
                                })}
                            </g>
                        )}

                        {/* X-axis tick labels */}
                        {buckets.map((bucket, index) => {
                            const showLabel = index === 0 || index === buckets.length - 1 || index % xLabelStep === 0;
                            if (!showLabel) return null;

                            return (
                                <text
                                    key={bucket.key}
                                    x={bucketX(index)}
                                    y={viewHeight - 6}
                                    textAnchor={index === 0 ? 'start' : index === buckets.length - 1 ? 'end' : 'middle'}
                                    fill={activeIndex === index ? 'var(--text)' : 'var(--text-faint)'}
                                    className="font-mono text-[10px]"
                                >
                                    {bucket.label}
                                </text>
                            );
                        })}

                        {/* Invisible hover hit bands */}
                        {buckets.map((bucket, index) => {
                            const x = bucketX(index);
                            const step = buckets.length > 1 ? plotWidth / (buckets.length - 1) : plotWidth;
                            const bandX = Math.max(padLeft, x - step / 2);
                            const bandWidth = Math.min(step, viewWidth - padRight - bandX);

                            return (
                                <rect
                                    key={`hit-${bucket.key}`}
                                    x={bandX}
                                    y={padTop}
                                    width={Math.max(8, bandWidth)}
                                    height={plotHeight + padBottom}
                                    fill="transparent"
                                    className="cursor-crosshair"
                                    onMouseEnter={() => setActiveIndex(index)}
                                />
                            );
                        })}
                    </svg>

                    {/* Floating hover inspection tooltip */}
                    {inspectedBucket && activeIndex !== null && (
                        <div
                            className="pointer-events-none absolute top-2 z-10 min-w-[168px] rounded-lg border border-line-strong bg-surface px-3 py-2 shadow-lg"
                            style={{
                                left:
                                    activeIndex > buckets.length * 0.6
                                        ? undefined
                                        : `${Math.min(72, Math.max(8, (activeIndex / Math.max(1, buckets.length - 1)) * 84))}%`,
                                right:
                                    activeIndex > buckets.length * 0.6
                                        ? `${Math.max(4, ((buckets.length - 1 - activeIndex) / Math.max(1, buckets.length - 1)) * 80)}%`
                                        : undefined,
                            }}
                        >
                            <div className="flex items-center justify-between gap-4 border-b border-line pb-1 text-[11px]">
                                <span className="font-medium text-foreground">{inspectedBucket.tooltipLabel}</span>
                                <span className="font-mono text-soft tabular-nums">
                                    {inspectedBucket.total.toLocaleString()} total
                                </span>
                            </div>
                            <div className="mt-1.5 space-y-1">
                                {series.map((item) => (
                                    <div
                                        key={item.key}
                                        className="flex items-center justify-between gap-4 text-[11.5px]"
                                    >
                                        <span className="inline-flex items-center gap-1.5 font-mono text-muted">
                                            <span
                                                className="size-1.5 rounded-full"
                                                style={{ backgroundColor: SERIES_COLOR[item.tone] }}
                                            />
                                            {item.label}
                                        </span>
                                        <span className="font-mono font-medium text-foreground tabular-nums">
                                            {(inspectedBucket.series[item.key] ?? 0).toLocaleString()}
                                        </span>
                                    </div>
                                ))}
                            </div>
                        </div>
                    )}
                </div>
            )}
        </section>
    );
}
