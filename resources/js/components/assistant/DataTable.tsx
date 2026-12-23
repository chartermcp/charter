import { type ReactNode, useState } from 'react';

import type { RecordSet } from './describe';
import type { Align } from './parseMarkdown';

export interface TableCell {
    text: string;
    title?: string;
    content?: ReactNode;
}

interface Props {
    label: string;
    columns: { label: string; align?: Align }[];
    rows: TableCell[][];
}

const NUMERIC = /^[-+]?[$€£¥]?\s?\d[\d,]*(?:\.\d+)?%?$/;
const DATE = /^\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}.*)?$/;
const IDENTIFIER = /^#[\w-]+$|^[0-9a-f]{8}-[0-9a-f-]{27}$/i;
const PREVIEW_ROWS = 25;

const TONES = {
    amber: ['bg-[#FEF3C7] text-[#92400E] dark:bg-[#FBBF24]/12 dark:text-[#FCD34D]', 'bg-warning'],
    blue: ['bg-[#DBEAFE] text-badge-post dark:bg-[#60A5FA]/14', 'bg-badge-post'],
    green: ['bg-success/10 text-success', 'bg-success'],
    red: ['bg-danger/10 text-danger', 'bg-danger'],
} as const;

function statusTone(value: string): keyof typeof TONES {
    if (/\b(fail(ed)?|errors?|cancel(l)?ed|rejected|overdue|blocked|disabled|expired)\b/i.test(value)) {
        return 'red';
    }
    if (/\b(pending|drafts?|review|on hold|paused|warning)\b/i.test(value)) {
        return 'amber';
    }
    if (/\b(completed?|paid|active|published|done|fulfilled|closed|resolved|enabled|approved)\b/i.test(value)) {
        return 'green';
    }
    return 'blue';
}

function StatusTag({ value }: { value: string }) {
    const words = value.replaceAll('_', ' ');
    const [tag, dot] = TONES[statusTone(words)];
    return (
        <span
            title={value}
            className={`inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 text-[12px] leading-4 font-medium ${tag}`}
        >
            <span aria-hidden className={`size-1.5 shrink-0 rounded-full ${dot}`} />
            {words.charAt(0).toUpperCase() + words.slice(1)}
        </span>
    );
}

function isStatusColumn(label: string): boolean {
    return /^(status|state)$/i.test(label.trim());
}

function cellClass(text: string): string {
    if (DATE.test(text)) {
        return 'font-mono text-[12px] whitespace-nowrap text-muted';
    }
    if (IDENTIFIER.test(text)) {
        return 'font-mono text-[12.5px] font-medium whitespace-nowrap text-foreground';
    }
    if (NUMERIC.test(text)) {
        return 'font-mono text-[12.5px] whitespace-nowrap text-foreground';
    }
    return 'min-w-[7rem] max-w-[24rem] text-[13px] text-foreground [overflow-wrap:anywhere]';
}

const ALIGN_CLASSES = { left: 'text-left', center: 'text-center', right: 'text-right' };

export function DataTable({ label, columns, rows }: Props) {
    const [expanded, setExpanded] = useState(false);
    const shown = expanded ? rows : rows.slice(0, PREVIEW_ROWS);
    const hidden = rows.length - shown.length;

    const aligned = columns.map((column, index) => {
        if (column.align) {
            return ALIGN_CLASSES[column.align];
        }
        const values = rows.map((row) => row[index]?.text ?? '').filter((text) => text !== '' && text !== '—');
        const numeric = values.length > 0 && values.every((text) => NUMERIC.test(text));
        return numeric ? 'text-right' : 'text-left';
    });

    return (
        <div className="w-full min-w-0 overflow-hidden rounded-[8px] border border-line">
            <div role="region" aria-label={label} tabIndex={0} className="focus-ring overflow-x-auto -outline-offset-2">
                <table className="w-full border-collapse">
                    <thead className="bg-surface-subtle">
                        <tr>
                            {columns.map((column, index) => (
                                <th
                                    key={index}
                                    scope="col"
                                    className={`h-8 px-3 text-[11px] font-semibold tracking-[0.08em] whitespace-nowrap text-faint uppercase ${aligned[index]}`}
                                >
                                    {column.label}
                                </th>
                            ))}
                        </tr>
                    </thead>
                    <tbody>
                        {shown.map((row, rowIndex) => (
                            <tr key={rowIndex} className="border-t border-line">
                                {columns.map((column, index) => {
                                    const cell = row[index] ?? { text: '' };
                                    const status =
                                        isStatusColumn(column.label) &&
                                        /^[\w -]{1,40}$/.test(cell.text) &&
                                        !NUMERIC.test(cell.text);
                                    return (
                                        <td
                                            key={index}
                                            title={cell.title}
                                            className={`h-9 px-3 py-1.5 leading-[18px] ${aligned[index]} ${
                                                status ? 'whitespace-nowrap' : cellClass(cell.text)
                                            }`}
                                        >
                                            {status ? <StatusTag value={cell.text} /> : (cell.content ?? cell.text)}
                                        </td>
                                    );
                                })}
                            </tr>
                        ))}
                    </tbody>
                </table>
            </div>
            {hidden > 0 && (
                <button
                    type="button"
                    onClick={() => setExpanded(true)}
                    className="focus-ring block w-full border-t border-line px-3 py-1.5 text-left text-[12px] font-medium text-muted -outline-offset-2 hover:text-foreground"
                >
                    Show {hidden} more {hidden === 1 ? 'row' : 'rows'}
                </button>
            )}
        </div>
    );
}

function recordCell(value: unknown): TableCell {
    if (value === null || value === undefined || value === '') {
        return { text: '—' };
    }
    if (typeof value === 'string') {
        if (DATE.test(value)) {
            return { text: value.slice(0, 10), title: value };
        }
        return value.length > 240 ? { text: `${value.slice(0, 240)}…`, title: value } : { text: value };
    }
    if (typeof value === 'number' || typeof value === 'boolean') {
        return { text: String(value) };
    }
    const json = JSON.stringify(value) ?? '';
    const short = json.length > 120 ? `${json.slice(0, 120)}…` : json;
    return { text: short, title: json, content: <code className="font-mono text-[12px]">{short}</code> };
}

function columnLabel(name: string): string {
    return name === 'created_at' ? 'Created' : name === 'updated_at' ? 'Updated' : name.replaceAll('_', ' ');
}

export function RecordTable({ records }: { records: RecordSet }) {
    const noun = records.resource ?? 'records';

    if (records.rows.length === 0) {
        return (
            <p className="rounded-[8px] border border-line px-3 py-2.5 text-[12.5px] text-muted">No records matched.</p>
        );
    }

    if (records.single) {
        const row = records.rows[0] ?? {};
        return (
            <DataTable
                label={`Record from ${noun}`}
                columns={[{ label: 'Field' }, { label: 'Value', align: 'left' }]}
                rows={records.columns.map((name) => [{ text: columnLabel(name) }, recordCell(row[name])])}
            />
        );
    }

    return (
        <DataTable
            label={`Records from ${noun}`}
            columns={records.columns.map((name) => ({ label: columnLabel(name) }))}
            rows={records.rows.map((row) => records.columns.map((name) => recordCell(row[name])))}
        />
    );
}
