import { Link, router } from '@inertiajs/react';
import { type ReactNode, useEffect, useMemo, useState } from 'react';

import { PageHeader } from '../../../components/console/PageHeader';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';

type MetricsWindow = '24h' | '7d' | '30d' | '90d';

interface MetricsFilters {
    provider: string;
    model: string;
    user: string;
}

interface MetricsUserOption {
    id: string;
    name: string;
}

interface MetricsTotals {
    conversations: number;
    runs: number;
    activeUsers: number;
    modelCalls: number;
    toolCalls: number;
    inputTokens: number;
    outputTokens: number;
    cacheReadTokens: number;
    cacheWriteTokens: number;
    reasoningTokens: number;
    promptChars: number;
    outputChars: number;
}

interface MetricsAverages {
    modelCalls: number;
    toolCalls: number;
    inputTokens: number;
    outputTokens: number;
    promptChars: number;
    outputChars: number;
}

interface MetricsLatency {
    avgMs: number | null;
    p95Ms: number | null;
}

interface MetricsTruncations {
    stepLimit: number;
    outputLimit: number;
}

interface MetricsToolUsage {
    tool: string;
    calls: number;
    completed: number;
    failed: number;
    skipped: number;
    abandoned: number;
    avgMs: number | null;
    p95Ms: number | null;
}

interface MetricsModelUsage {
    provider: string;
    model: string | null;
    totals: MetricsTotals;
}

interface MetricsDayUsage {
    day: string;
    totals: MetricsTotals;
}

interface MetricsUserUsage {
    userId: string | null;
    totals: MetricsTotals;
}

interface MetricsSummary {
    totals: MetricsTotals;
    runsPerConversation: number;
    perConversation: MetricsAverages;
    perRun: MetricsAverages;
    outcomes: Record<string, number>;
    failures: Record<string, number>;
    truncations: MetricsTruncations;
    duration: MetricsLatency;
    timeToFirstToken: MetricsLatency;
    models: MetricsModelUsage[];
    tools: MetricsToolUsage[];
    users: MetricsUserUsage[];
    days: MetricsDayUsage[];
}

interface MetricsPerson {
    userId: string | null;
    name: string;
    conversations: number;
    runs: number;
    inputTokens: number;
    outputTokens: number;
}

interface MetricsConversation {
    id: string;
    userId: string | null;
    userName: string;
    runs: number;
    model: string | null;
    tools: number;
    tokens: number;
    durationMs: number | null;
    lastRunAt: string;
}

interface ConversationRun {
    id: string;
    status: string;
    toolCalls: number;
    tokens: number;
    durationMs: number | null;
    createdAt: string;
}

interface ConversationToolMix {
    tool: string;
    calls: number;
}

interface SelectedConversation {
    id: string;
    userId: string | null;
    userName: string;
    lastRunAt: string;
    totals: MetricsTotals;
    duration: MetricsLatency;
    models: MetricsModelUsage[];
    tools: MetricsToolUsage[];
    runs: ConversationRun[];
    toolMix: ConversationToolMix[];
}

interface Props {
    window: MetricsWindow;
    filters: MetricsFilters;
    options: {
        providers: string[];
        models: string[];
        users: MetricsUserOption[];
    };
    summary: MetricsSummary;
    people: MetricsPerson[];
    conversations: MetricsConversation[];
    conversationTotal: number;
    todayRuns: number;
    terminalRuns: number;
    selectedConversation: SelectedConversation | null;
    assistantEnabled: boolean;
    chatUrl: string;
    metricsUrl: string;
}

const WINDOWS: { value: MetricsWindow; label: string }[] = [
    { value: '24h', label: '24h' },
    { value: '7d', label: '7d' },
    { value: '30d', label: '30d' },
    { value: '90d', label: '90d' },
];

const OUTCOME_ROWS: { key: string; label: string; barClass: string; textClass: string }[] = [
    { key: 'completed', label: 'Completed', barClass: 'bg-success', textClass: 'text-success' },
    { key: 'stopped', label: 'Stopped', barClass: 'bg-warning', textClass: 'text-warning' },
    { key: 'failed', label: 'Failed', barClass: 'bg-danger', textClass: 'text-danger' },
    { key: 'disconnected', label: 'Disconnected', barClass: 'bg-faint', textClass: 'text-muted' },
    { key: 'running', label: 'Running', barClass: 'bg-muted', textClass: 'text-muted' },
];

const FAILURE_ROWS: { key: string; label: string; always?: boolean }[] = [
    { key: 'rate_limited', label: 'Rate limited', always: true },
    { key: 'timed_out', label: 'Timed out', always: true },
    { key: 'rejected_key', label: 'Rejected key', always: true },
    { key: 'other', label: 'Other', always: true },
    { key: 'no_credit', label: 'No credit' },
    { key: 'overloaded', label: 'Overloaded' },
    { key: 'unreachable', label: 'Unreachable' },
];

const TOP_BAR_LINK =
    'focus-ring inline-flex h-8 items-center rounded-[8px] border border-line bg-surface px-3 text-[13px] font-medium text-foreground transition-colors hover:border-line-strong hover:bg-surface-subtle';

function formatCount(value: number): string {
    return value.toLocaleString('en-US');
}

function formatCompact(value: number): string {
    return new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 2 }).format(value);
}

function formatAverage(value: number, digits = 1): string {
    return value.toLocaleString('en-US', { maximumFractionDigits: digits, minimumFractionDigits: 0 });
}

function formatMs(value: number | null | undefined): string {
    if (value === null || value === undefined || Number.isNaN(value)) {
        return '—';
    }
    if (value < 1000) {
        return `${Math.round(value)}ms`;
    }
    return `${(value / 1000).toFixed(1)}s`;
}

function formatDayLabel(day: string): string {
    const [year, month, date] = day.split('-').map(Number);
    if (!year || !month || !date) {
        return day;
    }
    return new Date(Date.UTC(year, month - 1, date)).toLocaleString('en-US', {
        month: 'short',
        day: 'numeric',
        timeZone: 'UTC',
    });
}

function dayRangeLabel(days: MetricsDayUsage[]): string {
    if (days.length === 0) {
        return 'Questions asked in the console and charter assistant';
    }
    const first = formatDayLabel(days[0].day);
    const last = formatDayLabel(days[days.length - 1].day);
    const range = first === last ? first : `${first}–${last}`;
    return `Questions asked in the console and charter assistant · ${range}`;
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

function parseTimestamp(iso: string): number {
    const direct = Date.parse(iso);
    if (!Number.isNaN(direct)) {
        return direct;
    }
    return Date.parse(iso.replace(' ', 'T').replace(/ UTC$/, 'Z'));
}

function formatRelative(iso: string, now: number): string {
    if (iso.trim() === '') {
        return '—';
    }
    const then = parseTimestamp(iso);
    if (Number.isNaN(then)) {
        return iso;
    }
    const delta = Math.max(0, now - then);
    const minutes = Math.round(delta / 60_000);
    if (minutes < 1) {
        return 'just now';
    }
    if (minutes < 60) {
        return `${minutes}m ago`;
    }
    const hours = Math.round(minutes / 60);
    if (hours < 24) {
        return `${hours}h ago`;
    }
    const days = Math.round(hours / 24);
    if (days < 30) {
        return `${days}d ago`;
    }
    return iso.slice(0, 10);
}

function stableTimestamp(iso: string): string {
    if (iso.trim() === '') {
        return '—';
    }
    return iso.includes('T') ? iso.slice(0, 16).replace('T', ' ') : iso;
}

function RelativeTime({ iso }: { iso: string }) {
    const [label, setLabel] = useState(() => stableTimestamp(iso));

    useEffect(() => {
        setLabel(formatRelative(iso, Date.now()));
    }, [iso]);

    return <>{label}</>;
}

function personName(userId: string | null, name: string): string {
    if (name.trim() !== '') {
        return name;
    }
    return userId === null ? 'Terminal · charter assistant' : 'Unknown user';
}

function modelLabel(model: string | null): string {
    return model && model.trim() !== '' ? model : 'Default model';
}

function cachedTokens(totals: MetricsTotals): number {
    return totals.cacheReadTokens + totals.cacheWriteTokens;
}

function totalTokens(totals: MetricsTotals): number {
    return totals.inputTokens + totals.outputTokens;
}

function conversationDurationMs(conversation: SelectedConversation): number | null {
    const timed = conversation.runs
        .map((run) => run.durationMs)
        .filter((value): value is number => value !== null && value !== undefined);
    if (timed.length === 0) {
        return conversation.duration.avgMs;
    }
    return timed.reduce((sum, value) => sum + value, 0);
}

function queryFor(
    window: MetricsWindow,
    filters: MetricsFilters,
    conversation?: string | null,
): Record<string, string> {
    const query: Record<string, string> = { window };
    if (filters.provider !== '') {
        query.provider = filters.provider;
    }
    if (filters.model !== '') {
        query.model = filters.model;
    }
    if (filters.user !== '') {
        query.user = filters.user;
    }
    if (conversation) {
        query.conversation = conversation;
    }
    return query;
}

function FilterSelect({
    label,
    value,
    onChange,
    children,
}: {
    label: string;
    value: string;
    onChange: (value: string) => void;
    children: ReactNode;
}) {
    return (
        <label className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-line bg-surface px-3 text-[12.5px]">
            <span className="text-faint">{label}</span>
            <select
                value={value}
                onChange={(event) => onChange(event.target.value)}
                className="focus-ring max-w-[12rem] truncate bg-transparent font-medium text-foreground"
            >
                {children}
            </select>
        </label>
    );
}

function KpiCard({ label, value, meta, badge }: { label: string; value: string; meta: string; badge?: ReactNode }) {
    return (
        <section className="flex flex-col justify-between gap-3.5 rounded-[14px] border border-line bg-surface px-[18px] py-4">
            <div className="flex min-h-[30px] items-start justify-between gap-2">
                <span className="text-[11px] font-medium tracking-[0.06em] text-muted uppercase">{label}</span>
                {badge}
            </div>
            <span className="text-[28px] leading-8 font-semibold tracking-[-0.03em] text-foreground tabular-nums">
                {value}
            </span>
            <span className="text-[12.5px] leading-[18px] text-muted">{meta}</span>
        </section>
    );
}

function LatencyCell({
    label,
    value,
    meta,
    last = false,
}: {
    label: string;
    value: string;
    meta: string;
    last?: boolean;
}) {
    return (
        <div
            className={`flex min-w-0 flex-1 flex-col gap-1 px-[18px] py-3.5 ${last ? '' : 'border-b border-line sm:border-r sm:border-b-0'}`}
        >
            <span className="text-[11px] font-medium tracking-[0.06em] text-faint uppercase">{label}</span>
            <span className="text-[16px] font-semibold text-foreground">{value}</span>
            <span className="font-mono text-[12px] text-muted">{meta}</span>
        </div>
    );
}

function SectionCard({
    title,
    subtitle,
    aside,
    children,
}: {
    title: string;
    subtitle?: string;
    aside?: ReactNode;
    children: ReactNode;
}) {
    return (
        <section className="overflow-hidden rounded-[14px] border border-line bg-surface">
            <div className="flex flex-wrap items-start justify-between gap-3 px-5 pt-4 pb-3">
                <div className="min-w-0">
                    <h2 className="text-[14.5px] font-semibold text-foreground">{title}</h2>
                    {subtitle && <p className="mt-0.5 text-[12.5px] text-muted">{subtitle}</p>}
                </div>
                {aside}
            </div>
            {children}
        </section>
    );
}

function TableShell({ children }: { children: ReactNode }) {
    return (
        <div className="overflow-x-auto border-t border-line">
            <table className="w-full border-collapse text-left">{children}</table>
        </div>
    );
}

function Th({ children, className = '' }: { children: ReactNode; className?: string }) {
    return (
        <th
            className={`bg-surface-subtle px-5 py-2 text-[11px] font-medium tracking-[0.04em] text-faint uppercase ${className}`}
        >
            {children}
        </th>
    );
}

export default function AssistantMetrics({
    window: activeWindow,
    filters,
    options,
    summary,
    people,
    conversations,
    conversationTotal,
    todayRuns,
    terminalRuns,
    selectedConversation,
    assistantEnabled,
    chatUrl,
    metricsUrl,
}: Props) {
    const totals = summary.totals;
    const hasRuns = totals.runs > 0;
    const maxDayRuns = Math.max(0, ...summary.days.map((day) => day.totals.runs));
    const visibleDayLabels = visibleAxisLabelIndexes(summary.days.length);
    const showDayTotals = summary.days.length <= 14;
    const outcomeMax = Math.max(0, ...OUTCOME_ROWS.map((row) => summary.outcomes[row.key] ?? 0));

    const failureRows = useMemo(
        () =>
            FAILURE_ROWS.filter((row) => row.always || (summary.failures[row.key] ?? 0) > 0).map((row) => ({
                ...row,
                count: summary.failures[row.key] ?? 0,
            })),
        [summary.failures],
    );

    const navigate = (next: {
        window?: MetricsWindow;
        filters?: Partial<MetricsFilters>;
        conversation?: string | null;
    }) => {
        const nextFilters = { ...filters, ...next.filters };
        router.get(metricsUrl, queryFor(next.window ?? activeWindow, nextFilters, next.conversation), {
            preserveState: true,
            preserveScroll: true,
            replace: true,
        });
    };

    const closeConversation = () => navigate({ conversation: null });

    return (
        <ConsoleLayout
            title="Assistant metrics"
            breadcrumbs={[{ label: 'Charter' }, { label: 'Assistant', href: chatUrl }, { label: 'Metrics' }]}
            topBarActions={
                assistantEnabled ? (
                    <Link href={chatUrl} className={TOP_BAR_LINK}>
                        Open chat
                    </Link>
                ) : undefined
            }
        >
            <PageHeader
                title="Assistant metrics"
                subtitle="Usage across console and terminal chats. Counts, timings, and models only — never prompts, answers, or tool data."
            />

            <div className="mt-5 flex flex-wrap items-center justify-between gap-3">
                <div
                    role="tablist"
                    aria-label="Metrics time range"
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
                                onClick={() => {
                                    if (option.value !== activeWindow) {
                                        navigate({ window: option.value, conversation: null });
                                    }
                                }}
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

                <div className="flex flex-wrap items-center gap-2">
                    <FilterSelect
                        label="Provider"
                        value={filters.provider}
                        onChange={(provider) => navigate({ filters: { provider }, conversation: null })}
                    >
                        <option value="">All</option>
                        {filters.provider !== '' && !options.providers.includes(filters.provider) && (
                            <option value={filters.provider}>{filters.provider}</option>
                        )}
                        {options.providers.map((provider) => (
                            <option key={provider} value={provider}>
                                {provider}
                            </option>
                        ))}
                    </FilterSelect>
                    <FilterSelect
                        label="Model"
                        value={filters.model}
                        onChange={(model) => navigate({ filters: { model }, conversation: null })}
                    >
                        <option value="">All</option>
                        {filters.model !== '' && !options.models.includes(filters.model) && (
                            <option value={filters.model}>{filters.model}</option>
                        )}
                        {options.models.map((model) => (
                            <option key={model} value={model}>
                                {model}
                            </option>
                        ))}
                    </FilterSelect>
                    <FilterSelect
                        label="User"
                        value={filters.user}
                        onChange={(user) => navigate({ filters: { user }, conversation: null })}
                    >
                        <option value="">All</option>
                        {filters.user !== '' && !options.users.some((user) => user.id === filters.user) && (
                            <option value={filters.user}>{filters.user}</option>
                        )}
                        {options.users.map((user) => (
                            <option key={user.id} value={user.id}>
                                {user.name}
                            </option>
                        ))}
                    </FilterSelect>
                </div>
            </div>

            {!hasRuns ? (
                <div className="mt-5 rounded-[14px] border border-dashed border-line-strong bg-surface px-6 py-14 text-center">
                    <h2 className="text-[16px] font-semibold text-foreground">No runs in this window</h2>
                    <p className="mx-auto mt-1 max-w-md text-[13.5px] leading-relaxed text-muted">
                        Assistant metrics appear here after someone asks a question in the console or with{' '}
                        <code className="font-mono text-[12.5px]">charter assistant</code>. Try a longer window or clear
                        the filters.
                    </p>
                </div>
            ) : (
                <div className="mt-4 space-y-3">
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-4">
                        <KpiCard
                            label="Conversations"
                            value={formatCount(totals.conversations)}
                            meta={`${formatAverage(summary.runsPerConversation)} runs each`}
                        />
                        <KpiCard
                            label="Runs"
                            value={formatCount(totals.runs)}
                            meta={`${formatCount(totals.modelCalls)} model calls · ${formatCount(totals.toolCalls)} tools`}
                            badge={
                                <span className="shrink-0 font-mono text-[11.5px] font-medium text-muted tabular-nums">
                                    +{formatCount(todayRuns)} today
                                </span>
                            }
                        />
                        <KpiCard
                            label="Active users"
                            value={formatCount(totals.activeUsers)}
                            meta={
                                terminalRuns > 0
                                    ? `${formatCount(terminalRuns)} terminal ${terminalRuns === 1 ? 'run' : 'runs'}, no user`
                                    : 'No terminal runs'
                            }
                        />
                        <KpiCard
                            label="Tokens"
                            value={formatCompact(totalTokens(totals))}
                            meta={`${formatCompact(totals.inputTokens)} in · ${formatCompact(totals.outputTokens)} out`}
                        />
                    </div>

                    <section className="flex flex-col overflow-hidden rounded-[14px] border border-line bg-surface sm:flex-row">
                        <LatencyCell
                            label="Duration"
                            value={`${formatMs(summary.duration.avgMs)} avg`}
                            meta={`p95 ${formatMs(summary.duration.p95Ms)}`}
                        />
                        <LatencyCell
                            label="First token"
                            value={`${formatMs(summary.timeToFirstToken.avgMs)} avg`}
                            meta={`p95 ${formatMs(summary.timeToFirstToken.p95Ms)}`}
                        />
                        <LatencyCell
                            label="Per run"
                            value={`${formatAverage(summary.perRun.modelCalls)} model calls`}
                            meta={`${formatAverage(summary.perRun.toolCalls)} tool calls`}
                        />
                        <LatencyCell
                            label="Text length"
                            value={`${formatCount(Math.round(summary.perRun.promptChars))} prompt chars`}
                            meta={`${formatCount(Math.round(summary.perRun.outputChars))} out / run`}
                            last
                        />
                    </section>

                    <SectionCard
                        title="Runs by day"
                        subtitle={dayRangeLabel(summary.days)}
                        aside={
                            <span className="font-mono text-[12px] text-muted tabular-nums">
                                {formatCount(totals.runs)} runs
                            </span>
                        }
                    >
                        {summary.days.length === 0 ? (
                            <p className="border-t border-line px-5 py-10 text-center text-[13px] text-muted">
                                No daily totals in this window.
                            </p>
                        ) : (
                            <div className="flex h-[168px] items-end justify-between gap-2 px-6 pt-2 pb-5">
                                {summary.days.map((day, index) => {
                                    const height =
                                        maxDayRuns === 0
                                            ? 0
                                            : Math.max(
                                                  day.totals.runs > 0 ? 8 : 0,
                                                  (day.totals.runs / maxDayRuns) * 120,
                                              );
                                    return (
                                        <div key={day.day} className="flex min-w-0 flex-1 flex-col items-center gap-2">
                                            {showDayTotals && (
                                                <span className="font-mono text-[11px] text-faint tabular-nums">
                                                    {formatCount(day.totals.runs)}
                                                </span>
                                            )}
                                            <div
                                                className="w-full max-w-14 rounded-[6px] bg-accent"
                                                style={{ height }}
                                                title={`${formatDayLabel(day.day)} · ${formatCount(day.totals.runs)} runs`}
                                            />
                                            <span className="h-4 font-mono text-[11px] text-faint">
                                                {visibleDayLabels.has(index) ? formatDayLabel(day.day) : ''}
                                            </span>
                                        </div>
                                    );
                                })}
                            </div>
                        )}
                    </SectionCard>

                    <div className="grid grid-cols-1 gap-3 lg:grid-cols-[minmax(0,1.7fr)_minmax(280px,420px)]">
                        <SectionCard
                            title="Outcomes"
                            aside={
                                <span className="font-mono text-[12px] text-muted tabular-nums">
                                    {formatCount(totals.runs)} runs
                                </span>
                            }
                        >
                            <div className="flex flex-col gap-2.5 px-5 pb-4">
                                {OUTCOME_ROWS.filter(
                                    (row) => row.key !== 'running' || (summary.outcomes.running ?? 0) > 0,
                                ).map((row) => {
                                    const count = summary.outcomes[row.key] ?? 0;
                                    const width =
                                        outcomeMax === 0 ? 0 : Math.max(count > 0 ? 4 : 0, (count / outcomeMax) * 100);
                                    return (
                                        <div key={row.key} className="flex items-center gap-2.5">
                                            <span className="w-[92px] shrink-0 text-[13px] text-foreground">
                                                {row.label}
                                            </span>
                                            <div className="h-2 min-w-0 flex-1 rounded-full bg-sidebar">
                                                <div
                                                    className={`h-2 rounded-full ${row.barClass}`}
                                                    style={{ width: `${width}%` }}
                                                />
                                            </div>
                                            <span className="w-9 shrink-0 text-right font-mono text-[12px] text-foreground tabular-nums">
                                                {formatCount(count)}
                                            </span>
                                        </div>
                                    );
                                })}
                            </div>
                        </SectionCard>

                        <SectionCard title="Failures and limits">
                            <div className="flex flex-col gap-2 px-5 pb-2">
                                {failureRows.map((row) => (
                                    <div key={row.key} className="flex items-center justify-between gap-3">
                                        <span className="text-[13px] text-muted">{row.label}</span>
                                        <span className="font-mono text-[12px] text-foreground tabular-nums">
                                            {formatCount(row.count)}
                                        </span>
                                    </div>
                                ))}
                            </div>
                            <div className="mt-2 flex gap-4 border-t border-line px-5 py-3">
                                <div>
                                    <div className="text-[11px] font-medium tracking-[0.06em] text-faint uppercase">
                                        Step limit
                                    </div>
                                    <div className="text-[18px] font-semibold text-foreground tabular-nums">
                                        {formatCount(summary.truncations.stepLimit)}
                                    </div>
                                </div>
                                <div>
                                    <div className="text-[11px] font-medium tracking-[0.06em] text-faint uppercase">
                                        Output limit
                                    </div>
                                    <div className="text-[18px] font-semibold text-foreground tabular-nums">
                                        {formatCount(summary.truncations.outputLimit)}
                                    </div>
                                </div>
                            </div>
                        </SectionCard>
                    </div>

                    <SectionCard title="Models" subtitle="Provider and model used on each run">
                        {summary.models.length === 0 ? (
                            <p className="border-t border-line px-5 py-8 text-center text-[13px] text-muted">
                                No model usage in this window.
                            </p>
                        ) : (
                            <TableShell>
                                <thead>
                                    <tr>
                                        <Th>Model</Th>
                                        <Th>Runs</Th>
                                        <Th>Input</Th>
                                        <Th>Output</Th>
                                        <Th>Cached</Th>
                                        <Th>Share</Th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {summary.models.map((row) => {
                                        const share =
                                            totals.runs === 0 ? 0 : Math.round((row.totals.runs / totals.runs) * 100);
                                        return (
                                            <tr
                                                key={`${row.provider}-${row.model ?? 'default'}`}
                                                className="border-t border-line"
                                            >
                                                <td className="px-5 py-3">
                                                    <div className="font-mono text-[13px] font-medium text-foreground">
                                                        {modelLabel(row.model)}
                                                    </div>
                                                    <div className="text-[12px] text-faint">{row.provider}</div>
                                                </td>
                                                <td className="px-5 py-3 font-mono text-[13px] text-foreground tabular-nums">
                                                    {formatCount(row.totals.runs)}
                                                </td>
                                                <td className="px-5 py-3 font-mono text-[13px] text-foreground tabular-nums">
                                                    {formatCount(row.totals.inputTokens)}
                                                </td>
                                                <td className="px-5 py-3 font-mono text-[13px] text-foreground tabular-nums">
                                                    {formatCount(row.totals.outputTokens)}
                                                </td>
                                                <td className="px-5 py-3 font-mono text-[13px] text-foreground tabular-nums">
                                                    {formatCount(cachedTokens(row.totals))}
                                                </td>
                                                <td className="px-5 py-3 font-mono text-[13px] text-muted tabular-nums">
                                                    {share}%
                                                </td>
                                            </tr>
                                        );
                                    })}
                                </tbody>
                            </TableShell>
                        )}
                    </SectionCard>

                    <SectionCard title="Tools" subtitle="Read-only lookups Assistant ran while answering">
                        {summary.tools.length === 0 ? (
                            <p className="border-t border-line px-5 py-8 text-center text-[13px] text-muted">
                                No tools ran in this window.
                            </p>
                        ) : (
                            <TableShell>
                                <thead>
                                    <tr>
                                        <Th>Tool</Th>
                                        <Th>Calls</Th>
                                        <Th>Completed</Th>
                                        <Th>Failed</Th>
                                        <Th>Skipped</Th>
                                        <Th>Avg</Th>
                                        <Th>p95</Th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {summary.tools.map((row) => (
                                        <tr key={row.tool} className="border-t border-line">
                                            <td className="px-5 py-2.5 font-mono text-[12.5px] font-medium text-foreground">
                                                {row.tool}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(row.calls)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(row.completed)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(row.failed)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(row.skipped)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] text-muted tabular-nums">
                                                {formatMs(row.avgMs)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] text-muted tabular-nums">
                                                {formatMs(row.p95Ms)}
                                            </td>
                                        </tr>
                                    ))}
                                </tbody>
                            </TableShell>
                        )}
                    </SectionCard>

                    <SectionCard
                        title="People"
                        subtitle="Console users, plus terminal runs that have no signed-in user"
                    >
                        {people.length === 0 ? (
                            <p className="border-t border-line px-5 py-8 text-center text-[13px] text-muted">
                                No people in this window.
                            </p>
                        ) : (
                            <TableShell>
                                <thead>
                                    <tr>
                                        <Th>User</Th>
                                        <Th>Conversations</Th>
                                        <Th>Runs</Th>
                                        <Th>Input tokens</Th>
                                        <Th>Output tokens</Th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {people.map((person) => (
                                        <tr key={person.userId ?? 'terminal'} className="border-t border-line">
                                            <td className="px-5 py-2.5 text-[13px] text-foreground">
                                                {personName(person.userId, person.name)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(person.conversations)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(person.runs)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(person.inputTokens)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(person.outputTokens)}
                                            </td>
                                        </tr>
                                    ))}
                                </tbody>
                            </TableShell>
                        )}
                    </SectionCard>

                    <SectionCard
                        title="Conversations"
                        subtitle="Open a row for that chat's runs. Titles and messages are not stored."
                        aside={
                            <span className="text-[12.5px] text-faint tabular-nums">
                                {formatCount(conversationTotal)}{' '}
                                {conversationTotal === 1 ? 'conversation' : 'conversations'}
                            </span>
                        }
                    >
                        {conversations.length === 0 ? (
                            <p className="border-t border-line px-5 py-8 text-center text-[13px] text-muted">
                                No conversations in this window.
                            </p>
                        ) : (
                            <TableShell>
                                <thead>
                                    <tr>
                                        <Th>Conversation</Th>
                                        <Th>User</Th>
                                        <Th>Runs</Th>
                                        <Th>Model</Th>
                                        <Th>Tools</Th>
                                        <Th>Tokens</Th>
                                        <Th>Duration</Th>
                                        <Th>Last run</Th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {conversations.map((conversation) => (
                                        <tr
                                            key={conversation.id}
                                            role="button"
                                            tabIndex={0}
                                            onClick={() => navigate({ conversation: conversation.id })}
                                            onKeyDown={(event) => {
                                                if (event.key === 'Enter' || event.key === ' ') {
                                                    event.preventDefault();
                                                    navigate({ conversation: conversation.id });
                                                }
                                            }}
                                            className="cursor-pointer border-t border-line transition-colors hover:bg-surface-subtle/70"
                                        >
                                            <td className="px-5 py-2.5 font-mono text-[12.5px] font-medium text-foreground">
                                                {conversation.id}
                                            </td>
                                            <td
                                                className={`px-5 py-2.5 text-[13px] ${
                                                    conversation.userId === null ? 'text-muted' : 'text-foreground'
                                                }`}
                                            >
                                                {personName(conversation.userId, conversation.userName)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(conversation.runs)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[12.5px] text-foreground">
                                                {conversation.model || '—'}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCount(conversation.tools)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatCompact(conversation.tokens)}
                                            </td>
                                            <td className="px-5 py-2.5 font-mono text-[13px] tabular-nums">
                                                {formatMs(conversation.durationMs)}
                                            </td>
                                            <td className="px-5 py-2.5 text-[13px] text-muted">
                                                <RelativeTime iso={conversation.lastRunAt} />
                                            </td>
                                        </tr>
                                    ))}
                                </tbody>
                            </TableShell>
                        )}
                    </SectionCard>
                </div>
            )}

            <p className="mt-4 rounded-[10px] border border-line bg-surface px-4 py-3 text-[12.5px] leading-relaxed text-muted">
                Metrics stay after a conversation or user is deleted. They keep IDs, counts, timings, and fixed
                categories only. Capture starts when this version is deployed; earlier chats are not backfilled.
            </p>

            <SlideOverDrawer
                open={selectedConversation !== null}
                onClose={closeConversation}
                title={selectedConversation?.id ?? ''}
                monoTitle
                badge={
                    selectedConversation && (
                        <span className="rounded-[5px] bg-surface-subtle px-2 py-0.5 font-mono text-[10px] font-semibold tracking-[0.04em] text-muted uppercase">
                            {formatCount(selectedConversation.totals.runs)}{' '}
                            {selectedConversation.totals.runs === 1 ? 'run' : 'runs'}
                        </span>
                    )
                }
                subtitle={
                    selectedConversation ? (
                        <>
                            {personName(selectedConversation.userId, selectedConversation.userName)} · last run{' '}
                            <RelativeTime iso={selectedConversation.lastRunAt} /> · metrics only
                        </>
                    ) : undefined
                }
                footer={
                    selectedConversation ? (
                        <>
                            <span className="text-[12.5px] text-muted">Prompts and answers are not stored</span>
                            <span className="text-[12.5px] font-medium text-foreground">Kept after delete</span>
                        </>
                    ) : undefined
                }
            >
                {selectedConversation && <ConversationDrawerBody conversation={selectedConversation} />}
            </SlideOverDrawer>
        </ConsoleLayout>
    );
}

function ConversationDrawerBody({ conversation }: { conversation: SelectedConversation }) {
    const durationMs = conversationDurationMs(conversation);
    const modelLine =
        conversation.models.length === 0
            ? 'No model recorded'
            : conversation.models
                  .map(
                      (row) =>
                          `${row.provider} · ${modelLabel(row.model)} · ${formatCount(row.totals.modelCalls)} model ${
                              row.totals.modelCalls === 1 ? 'call' : 'calls'
                          }`,
                  )
                  .join(' · ');
    const toolLine =
        conversation.toolMix.length === 0
            ? 'No tools ran'
            : conversation.toolMix.map((item) => `${item.tool} ${formatCount(item.calls)}`).join(' · ');

    return (
        <div className="space-y-4">
            <div className="grid grid-cols-3 gap-2">
                <div className="rounded-[10px] border border-line bg-surface-subtle px-3 py-2.5">
                    <div className="text-[11px] text-faint">Tokens</div>
                    <div className="text-[15px] font-semibold text-foreground tabular-nums">
                        {formatCompact(totalTokens(conversation.totals))}
                    </div>
                </div>
                <div className="rounded-[10px] border border-line bg-surface-subtle px-3 py-2.5">
                    <div className="text-[11px] text-faint">Tools</div>
                    <div className="text-[15px] font-semibold text-foreground tabular-nums">
                        {formatCount(conversation.totals.toolCalls)}
                    </div>
                </div>
                <div className="rounded-[10px] border border-line bg-surface-subtle px-3 py-2.5">
                    <div className="text-[11px] text-faint">Duration</div>
                    <div className="text-[15px] font-semibold text-foreground tabular-nums">{formatMs(durationMs)}</div>
                </div>
            </div>

            <p className="text-[12.5px] text-muted">
                {formatCompact(conversation.totals.inputTokens)} input ·{' '}
                {formatCompact(conversation.totals.outputTokens)} output ·{' '}
                {formatCompact(cachedTokens(conversation.totals))} cached
            </p>

            <section className="space-y-1.5">
                <h3 className="text-[12px] font-semibold text-foreground">Model</h3>
                <p className="font-mono text-[12.5px] text-muted">{modelLine}</p>
            </section>

            <section className="space-y-2">
                <h3 className="text-[12px] font-semibold text-foreground">Runs</h3>
                <div className="overflow-hidden rounded-[10px] border border-line">
                    {conversation.runs.map((run, index) => {
                        const outcome = OUTCOME_ROWS.find((row) => row.key === run.status);
                        return (
                            <div
                                key={run.id}
                                className="flex items-center gap-2 border-b border-line px-3 py-2.5 last:border-b-0"
                            >
                                <span className="w-7 shrink-0 font-mono text-[12px] text-faint">{index + 1}</span>
                                <span
                                    className={`w-[84px] shrink-0 text-[12.5px] ${outcome?.textClass ?? 'text-foreground'}`}
                                >
                                    {outcome?.label ?? run.status}
                                </span>
                                <span className="w-[70px] shrink-0 font-mono text-[12px] text-foreground">
                                    {formatCount(run.toolCalls)} {run.toolCalls === 1 ? 'tool' : 'tools'}
                                </span>
                                <span className="w-[70px] shrink-0 font-mono text-[12px] text-foreground tabular-nums">
                                    {formatCompact(run.tokens)}
                                </span>
                                <span className="min-w-0 flex-1 text-right font-mono text-[12px] text-muted tabular-nums">
                                    {formatMs(run.durationMs)}
                                </span>
                            </div>
                        );
                    })}
                </div>
            </section>

            <section className="space-y-1.5">
                <h3 className="text-[12px] font-semibold text-foreground">Tools in this chat</h3>
                <p className="font-mono text-[12.5px] leading-5 text-muted">{toolLine}</p>
            </section>
        </div>
    );
}
