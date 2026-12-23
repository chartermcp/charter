import { asRecord } from './stream';
import type { ChatMessage, Step, ToolStep } from './types';

export type StepState = 'running' | 'completed' | 'failed' | 'stopped';

export interface RecordSet {
    resource: string | null;
    columns: string[];
    rows: Record<string, unknown>[];
    total: number | null;
    single: boolean;
}

function plural(count: number, noun: string): string {
    return `${count.toLocaleString('en-US')} ${noun}${count === 1 ? '' : 's'}`;
}

function humanize(name: string): string {
    const words = name.replace(/[_-]+/g, ' ').trim();
    return words === '' ? 'Tool' : words.charAt(0).toUpperCase() + words.slice(1);
}

export function formatDuration(milliseconds: number): string {
    const seconds = Math.max(1, Math.round(milliseconds / 1000));
    if (seconds < 60) {
        return `${seconds}s`;
    }
    const rest = seconds % 60;
    return rest === 0 ? `${Math.floor(seconds / 60)}m` : `${Math.floor(seconds / 60)}m ${rest}s`;
}

export function stepCount(count: number): string {
    return plural(count, 'step');
}

/** A step that never finished takes the outcome of its run. */
export function stepState(step: Step, message: ChatMessage): StepState {
    const running = step.kind === 'tool' ? step.state === 'running' : step.streaming === true;
    if (!running) {
        return step.kind === 'tool' ? step.state : 'completed';
    }
    return message.status === 'running' ? 'running' : 'stopped';
}

function rowFrom(value: unknown): Record<string, unknown> | null {
    const record = asRecord(value);
    const attributes = asRecord(record?.attributes);
    return record && attributes && 'id' in record ? { id: record.id, ...attributes } : null;
}

/** Read the JSON:API document returned by `list_records` and `show_record`. */
export function recordSet(result: unknown): RecordSet | null {
    const document = asRecord(result);
    if (!document || !('data' in document)) {
        return null;
    }

    const single = !Array.isArray(document.data);
    const items: unknown[] = Array.isArray(document.data) ? document.data : [document.data];
    const rows = items.map(rowFrom);
    if (rows.some((row) => row === null)) {
        return null;
    }

    const present = rows as Record<string, unknown>[];
    const names = new Set(present.flatMap((row) => Object.keys(row)));
    // The readable fields come first; the long record id would otherwise push them out of view.
    const trailing = ['id', 'created_at', 'updated_at'].filter((name) => names.delete(name));
    const total = asRecord(document.meta)?.total;
    const type = asRecord(items[0])?.type;

    return {
        resource: typeof type === 'string' ? type : null,
        columns: [...names, ...trailing],
        rows: present,
        total: typeof total === 'number' ? total : null,
        single,
    };
}

function argument(step: ToolStep, name: string): string {
    const value = asRecord(step.arguments)?.[name];
    return typeof value === 'string' ? value.trim() : '';
}

const TOOL_VERBS: Record<string, { running: string; done: string; noun: string }> = {
    list_resources: { running: 'Listing resources', done: 'Listed resources', noun: '' },
    describe_resource: { running: 'Describing', done: 'Described', noun: 'resource' },
    list_records: { running: 'Reading', done: 'Read', noun: 'records' },
    show_record: { running: 'Opening', done: 'Opened', noun: 'record' },
};

export function stepTitle(step: Step, state: StepState): string {
    if (step.kind === 'reasoning') {
        return 'Thinking';
    }
    const verbs = TOOL_VERBS[step.name];
    if (!verbs) {
        return humanize(step.name);
    }
    const verb = state === 'completed' ? verbs.done : verbs.running;
    if (verbs.noun === '') {
        return verb;
    }
    const resource = argument(step, 'resource');
    if (step.name === 'show_record' && resource !== '') {
        return `${verb} a record from ${resource}`;
    }
    return `${verb} ${resource || verbs.noun}`;
}

function firstLine(text: string): string {
    const line =
        text
            .split('\n')
            .map((part) => part.replace(/^[#>\s*-]+|[*_`]+/g, '').trim())
            .find((part) => part !== '') ?? '';
    return line.length > 160 ? `${line.slice(0, 160)}…` : line;
}

function filterSummary(step: ToolStep): string {
    const filters = Object.keys(asRecord(asRecord(step.arguments)?.filter) ?? {}).length;
    return filters === 0 ? '' : ` with ${plural(filters, 'filter')}`;
}

function resultSummary(step: ToolStep): string {
    const result = asRecord(step.result);

    if (step.name === 'list_resources' && Array.isArray(result?.resources)) {
        return `${plural(result.resources.length, 'resource')} you can read`;
    }
    if (step.name === 'describe_resource' && result) {
        const readOnly = asRecord(result.resource)?.read_only === true;
        return Array.isArray(result.fields)
            ? `${readOnly ? 'Read-only schema' : 'Schema'} with ${plural(result.fields.length, 'field')}`
            : 'Details returned';
    }

    const records = recordSet(step.result);
    if (records?.single) {
        return `${plural(records.columns.length, 'field')} returned`;
    }
    if (records) {
        const total = records.total ?? records.rows.length;
        return `${plural(total, 'record')} found${filterSummary(step)}`;
    }
    return step.result === null ? 'Finished with no result' : 'Result returned';
}

export function stepSummary(step: Step, state: StepState): string {
    if (step.kind === 'reasoning') {
        return firstLine(step.text) || (state === 'running' ? 'Working out what to do next' : 'No summary available');
    }
    switch (state) {
        case 'running':
            return `Calling ${step.name}${filterSummary(step)}`;
        case 'failed':
            return firstLine(step.error ?? '') || 'The tool call failed';
        case 'stopped':
            return 'Did not finish';
        default:
            return resultSummary(step);
    }
}

/** What the running turn is doing now, for the working note and screen reader status. */
export function currentActivity(message: ChatMessage): string {
    if (message.content !== '') {
        return 'Writing the answer';
    }
    const step = message.steps.at(-1);
    return step && stepState(step, message) === 'running' ? stepTitle(step, 'running') : 'Thinking';
}

const INLINE_JSON_WIDTH = 72;

/** Pretty JSON that keeps short objects and arrays on one line. */
export function formatJson(value: unknown, indent = ''): string {
    if (value === null || typeof value !== 'object') {
        return JSON.stringify(value) ?? 'null';
    }

    const inner = `${indent}  `;
    const isArray = Array.isArray(value);
    const parts = isArray
        ? value.map((item) => formatJson(item, inner))
        : Object.entries(value).map(([key, item]) => `${JSON.stringify(key)}: ${formatJson(item, inner)}`);
    const [open, close] = isArray ? ['[', ']'] : ['{', '}'];
    if (parts.length === 0) {
        return open + close;
    }

    const inline = isArray ? `[${parts.join(', ')}]` : `{ ${parts.join(', ')} }`;
    if (inline.length + indent.length <= INLINE_JSON_WIDTH && !inline.includes('\n')) {
        return inline;
    }
    return `${open}\n${parts.map((part) => inner + part).join(',\n')}\n${indent}${close}`;
}
