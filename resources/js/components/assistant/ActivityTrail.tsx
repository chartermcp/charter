import { type ReactNode, useId, useState } from 'react';

import { CheckIcon, ChevronDownIcon, ChevronRightIcon, XIcon } from '../console/icons';
import { CodeWell } from './CodeWell';
import { RecordTable } from './DataTable';
import {
    formatDuration,
    formatJson,
    type RecordSet,
    recordSet,
    type StepState,
    stepCount,
    stepState,
    stepSummary,
    stepTitle,
} from './describe';
import { Markdown } from './Markdown';
import type { ChatMessage, Step, ToolStep } from './types';

const labelClass = 'text-[11px] leading-[14px] font-semibold tracking-[0.06em] text-faint uppercase';

const RUN_STATUS: Record<ChatMessage['status'], { label: string; dot: string }> = {
    running: { label: 'Running', dot: 'bg-warning motion-safe:animate-pulse' },
    completed: { label: 'Completed', dot: 'bg-success' },
    stopped: { label: 'Stopped', dot: 'bg-muted' },
    failed: { label: 'Failed', dot: 'bg-danger' },
    awaiting_approval: { label: 'Needs approval', dot: 'bg-warning' },
};

const STEP_STATUS: Record<StepState, string> = {
    running: 'Running',
    completed: 'Completed',
    failed: 'Failed',
    stopped: 'Stopped',
};

function trailTitle(message: ChatMessage): string {
    if (message.status === 'running') {
        return 'Working';
    }
    return message.durationMs === null ? 'Worked' : `Worked for ${formatDuration(message.durationMs)}`;
}

function Chevron({ open }: { open: boolean }) {
    return (
        <ChevronRightIcon
            aria-hidden
            className={`size-3 shrink-0 text-faint motion-safe:transition-transform ${open ? 'rotate-90' : ''}`}
        />
    );
}

export function ActivityTrail({ message }: { message: ChatMessage }) {
    const [toggled, setToggled] = useState<boolean | null>(null);
    const panelId = useId();
    const cutShort = message.status === 'stopped' || message.status === 'failed';
    const open = toggled ?? (message.status === 'running' || cutShort);
    const status = RUN_STATUS[message.status];

    return (
        <div className="w-full min-w-0 overflow-hidden rounded-[10px] border border-line bg-surface">
            <button
                type="button"
                aria-expanded={open}
                aria-controls={panelId}
                onClick={() => setToggled(!open)}
                className="focus-ring flex w-full items-center justify-between gap-2.5 rounded-[10px] bg-surface-subtle px-3 py-2 text-left -outline-offset-2"
            >
                <span className="flex min-w-0 items-center gap-2">
                    <Chevron open={open} />
                    <span className="text-[13px] leading-[18px] font-medium text-foreground">
                        {trailTitle(message)}
                    </span>
                    <span className="text-[12px] leading-4 text-faint">{stepCount(message.steps.length)}</span>
                </span>
                <span className="flex shrink-0 items-center gap-1.5 rounded-full border border-line bg-surface px-2 py-0.5 text-[11.5px] leading-4 text-muted">
                    <span aria-hidden className={`size-1.5 rounded-full ${status.dot}`} />
                    {status.label}
                </span>
            </button>
            <div id={panelId} hidden={!open}>
                {open && (
                    <ul aria-label="Steps">
                        {message.steps.map((step, index) => {
                            const state = stepState(step, message);
                            return (
                                <StepRow
                                    key={index}
                                    step={step}
                                    state={state}
                                    // Show where the run ended without making the reader look for it.
                                    startsOpen={cutShort && state !== 'completed' && index === message.steps.length - 1}
                                />
                            );
                        })}
                    </ul>
                )}
            </div>
        </div>
    );
}

function StepStatus({ state }: { state: StepState }) {
    return (
        <span className="flex size-4 shrink-0 items-center justify-center">
            {state === 'completed' && <CheckIcon aria-hidden className="size-3.5 text-success" />}
            {state === 'failed' && <XIcon aria-hidden className="size-3.5 text-danger" />}
            {state === 'running' && (
                <span aria-hidden className="size-2 rounded-full bg-warning motion-safe:animate-pulse" />
            )}
            {state === 'stopped' && <span aria-hidden className="size-2 rounded-[2px] bg-muted" />}
            <span className="sr-only">{STEP_STATUS[state]}:</span>
        </span>
    );
}

function StepRow({ step, state, startsOpen }: { step: Step; state: StepState; startsOpen: boolean }) {
    const [toggled, setToggled] = useState<boolean | null>(null);
    const open = toggled ?? startsOpen;
    const panelId = useId();

    return (
        <li className="border-t border-line">
            <button
                type="button"
                aria-expanded={open}
                aria-controls={panelId}
                onClick={() => setToggled(!open)}
                className="focus-ring flex min-h-10 w-full items-center gap-2.5 px-3 py-2 text-left -outline-offset-2 hover:bg-surface-subtle"
            >
                <span className="flex size-4 shrink-0 items-center justify-center">
                    <Chevron open={open} />
                </span>
                <StepStatus state={state} />
                <span className="min-w-0 flex-1">
                    <span className="block truncate text-[13px] leading-[18px] font-medium text-foreground">
                        {stepTitle(step, state)}
                    </span>
                    <span
                        className={`mt-px block truncate text-[12px] leading-4 ${state === 'failed' ? 'text-badge-danger' : 'text-muted'}`}
                    >
                        {stepSummary(step, state)}
                    </span>
                </span>
                {step.kind === 'tool' && (
                    <span className="hidden shrink-0 font-mono text-[11px] leading-4 text-faint @lg:block">
                        {step.name}
                    </span>
                )}
            </button>
            <div id={panelId} hidden={!open}>
                {open && (
                    <div className="space-y-2 bg-surface-subtle px-3 pt-1 pb-3 @lg:pl-[54px]">
                        {step.kind === 'reasoning' ? (
                            <>
                                <p className={labelClass}>Thought</p>
                                <Markdown source={step.text} streaming={state === 'running'} quiet />
                            </>
                        ) : (
                            <ToolDetails step={step} state={state} />
                        )}
                    </div>
                )}
            </div>
        </li>
    );
}

function ToolDetails({ step, state }: { step: ToolStep; state: StepState }) {
    return (
        <>
            <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
                <p className="flex items-center gap-2">
                    <span className={labelClass}>Tool</span>
                    <span className="font-mono text-[12.5px] leading-[18px] font-medium text-foreground">
                        {step.name}
                    </span>
                </p>
                <p className="flex items-center gap-2">
                    <span className={labelClass}>Status</span>
                    <span className={`text-[12.5px] ${state === 'failed' ? 'text-badge-danger' : 'text-foreground'}`}>
                        {STEP_STATUS[state]}
                    </span>
                </p>
            </div>
            <p className={labelClass}>Arguments</p>
            <CodeWell text={formatJson(step.arguments ?? {})} label={`Arguments for ${step.name}`} json />
            <ToolResult step={step} state={state} />
        </>
    );
}

function ToolResult({ step, state }: { step: ToolStep; state: StepState }) {
    const records = recordSet(step.result);
    let kind = '';
    let body: ReactNode;

    if (state === 'failed') {
        body = (
            <p className="rounded-[6px] border border-danger/30 bg-danger/5 px-2.5 py-2 text-[12.5px] leading-[18px] text-badge-danger [overflow-wrap:anywhere]">
                {step.error || 'The tool call failed.'}
            </p>
        );
    } else if (step.result === null || step.result === undefined) {
        body = (
            <p className="text-[12.5px] text-muted">
                {state === 'running'
                    ? 'Waiting for the result.'
                    : state === 'stopped'
                      ? 'The run ended before a result arrived.'
                      : 'No result was returned.'}
            </p>
        );
    } else if (records) {
        kind = records.single
            ? 'record'
            : [records.resource, returnedCount(records, 'records')].filter(Boolean).join(' · ');
        body =
            records.single || records.rows.length === 0 ? (
                <RecordTable records={records} />
            ) : (
                <Records records={records} />
            );
    } else if (typeof step.result === 'string') {
        kind = 'text';
        body = <CodeWell text={step.result} label={`Result from ${step.name}`} />;
    } else {
        kind = 'JSON';
        body = <CodeWell text={formatJson(step.result)} label={`Result from ${step.name}`} json />;
    }

    return (
        <>
            <div className="flex items-center justify-between gap-3">
                <p className={labelClass}>{state === 'failed' ? 'Error' : 'Result'}</p>
                {kind !== '' && (
                    <p className="font-mono text-[11px] leading-[14px] text-faint">
                        {state === 'running' ? `${kind} · partial` : kind}
                    </p>
                )}
            </div>
            {body}
        </>
    );
}

function returnedCount(records: RecordSet, noun: string): string {
    const returned = records.rows.length.toLocaleString('en-US');
    return records.total === null
        ? `${returned} ${noun}`
        : `${returned} of ${records.total.toLocaleString('en-US')} ${noun}`;
}

/** The answer usually repeats these rows, so the step only counts them until the reader asks. */
function Records({ records }: { records: RecordSet }) {
    const [open, setOpen] = useState(false);
    const tableId = useId();

    return (
        <>
            <div className="flex min-h-10 items-center justify-between gap-3 rounded-[8px] border border-line bg-surface pr-1.5 pl-3">
                <p className="min-w-0 text-[12.5px] leading-[18px] text-muted">
                    Returned {returnedCount(records, records.resource ?? 'records')}.
                </p>
                <button
                    type="button"
                    aria-expanded={open}
                    aria-controls={tableId}
                    onClick={() => setOpen(!open)}
                    className="focus-ring inline-flex h-8 shrink-0 items-center gap-1.5 rounded-[6px] px-1.5 text-[12.5px] font-medium text-foreground"
                >
                    {open ? 'Hide records' : 'Show records'}
                    <ChevronDownIcon
                        aria-hidden
                        className={`size-3 text-faint motion-safe:transition-transform ${open ? 'rotate-180' : ''}`}
                    />
                </button>
            </div>
            <div id={tableId} hidden={!open}>
                {open && <RecordTable records={records} />}
            </div>
        </>
    );
}
