import { Fragment, useEffect, useState, type ReactNode } from 'react';

const focusRing = 'focus-ring';

const wellClass =
    'w-full min-w-0 overflow-hidden rounded-[12px] border border-[#3B3B48] bg-[#16161B] text-[#E4E4E7] dark:border-[#525262]';
const headerClass = 'flex items-center gap-3 border-b border-[#2A2A35] bg-[#1C1C24] px-3.5 py-2.5';
const quietClass = 'text-xs font-medium text-[#E4E4E7]';
const codeClass =
    'max-w-full min-w-0 overflow-x-auto px-4 py-3.5 font-mono text-[12px] leading-[20px] break-words whitespace-pre-wrap text-[#E4E4E7]';

type Sample = 'curl' | 'json';

function statusBadgeTone(status: number): string {
    if (status >= 200 && status < 300) {
        return 'bg-[#4ADE80]/14 text-[#4ADE80]';
    }
    if (status === 422 || (status >= 300 && status < 400)) {
        return 'bg-[#FBBF24]/16 text-[#FBBF24]';
    }
    return 'bg-[#F0625A]/16 text-[#FF8A82]';
}

const copyClass =
    'rounded-[5px] bg-white/[0.08] px-2 py-0.5 text-[11px] font-medium text-[#E4E4E7] hover:bg-white/[0.14] hover:text-[#FAFAFA]';

export function CopyButton({
    text,
    label,
    icon,
    className = copyClass,
}: {
    text: string;
    label: string;
    icon?: ReactNode;
    className?: string;
}) {
    const [status, setStatus] = useState<'idle' | 'copied' | 'failed'>('idle');

    useEffect(() => {
        if (status === 'idle') return;
        const timeout = window.setTimeout(() => setStatus('idle'), 2000);
        return () => window.clearTimeout(timeout);
    }, [status]);

    const display = status === 'copied' ? 'Copied' : status === 'failed' ? 'Failed' : 'Copy';

    return (
        <button
            type="button"
            aria-label={status === 'copied' ? 'Copied' : status === 'failed' ? 'Copy failed' : label}
            className={`transition-colors ${className} ${focusRing}`}
            onClick={() => {
                if (!navigator.clipboard) {
                    setStatus('failed');
                    return;
                }
                void navigator.clipboard.writeText(text).then(
                    () => setStatus('copied'),
                    () => setStatus('failed'),
                );
            }}
        >
            {icon}
            <span aria-live="polite">{display}</span>
        </button>
    );
}

function SampleSwitch({ value, onChange }: { value: Sample; onChange: (sample: Sample) => void }) {
    const options: { id: Sample; label: string }[] = [
        { id: 'curl', label: 'cURL' },
        { id: 'json', label: 'JSON' },
    ];

    return (
        <div
            role="group"
            aria-label="Request sample"
            className="flex items-center gap-0.5 rounded-[6px] bg-white/[0.06] p-0.5"
        >
            {options.map((option) => {
                const selected = value === option.id;
                return (
                    <button
                        key={option.id}
                        type="button"
                        aria-pressed={selected}
                        className={`rounded-[4px] px-2 py-0.5 text-[11px] font-medium transition-colors ${focusRing} ${
                            selected ? 'bg-white/[0.14] text-[#FAFAFA]' : 'text-[#A1A1AA] hover:text-[#E4E4E7]'
                        }`}
                        onClick={() => onChange(option.id)}
                    >
                        {option.label}
                    </button>
                );
            })}
        </div>
    );
}

function Well({
    leading,
    language,
    copy,
    note,
    children,
}: {
    leading: ReactNode;
    language?: ReactNode;
    copy?: { text: string; label: string };
    note?: string;
    children: ReactNode;
}) {
    return (
        <div className={wellClass}>
            <div className={headerClass}>
                <div className="flex min-w-0 items-center gap-2">{leading}</div>
                <div className="ml-auto flex shrink-0 items-center gap-2.5">
                    {language}
                    {copy && <CopyButton text={copy.text} label={copy.label} />}
                </div>
            </div>
            {note && (
                <div className="border-b border-[#2A2A35] bg-[#191921] px-4 py-1.5 font-mono text-[11px] text-[#A1A1AA]">
                    {note}
                </div>
            )}
            {children}
        </div>
    );
}

const JSON_TOKEN =
    /("(?:\\.|[^"\\])*")\s*:|("(?:\\.|[^"\\])*")|\b(true|false|null)\b|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)/g;

export function highlightJson(source: string): ReactNode {
    const parts: ReactNode[] = [];
    let lastIndex = 0;
    let key = 0;

    for (const match of source.matchAll(JSON_TOKEN)) {
        const index = match.index ?? 0;
        if (index > lastIndex) {
            parts.push(source.slice(lastIndex, index));
        }

        if (match[1] !== undefined) {
            const full = match[0];
            const colonPart = full.slice(match[1].length);
            parts.push(
                <Fragment key={key++}>
                    <span className="text-[#93C5FD]">{match[1]}</span>
                    {colonPart}
                </Fragment>,
            );
        } else if (match[2] !== undefined) {
            parts.push(
                <span key={key++} className="text-[#86EFAC]">
                    {match[2]}
                </span>,
            );
        } else if (match[3] !== undefined) {
            parts.push(
                <span key={key++} className="text-[#FBBF24]">
                    {match[3]}
                </span>,
            );
        } else if (match[4] !== undefined) {
            parts.push(
                <span key={key++} className="text-[#E4E4E7]">
                    {match[4]}
                </span>,
            );
        }

        lastIndex = index + match[0].length;
    }

    if (lastIndex < source.length) {
        parts.push(source.slice(lastIndex));
    }

    return parts;
}

const CURL_TOKEN =
    /(^\s*curl\b)|('(?:\\.|[^'\\])*'|"(?:\\.|[^"\\])*")|(https?:\/\/[^\s'"]+)|(\s-[A-Za-z-]+|\s--[A-Za-z-]+)/gm;

function highlightCurl(source: string): ReactNode {
    const parts: ReactNode[] = [];
    let lastIndex = 0;
    let key = 0;

    for (const match of source.matchAll(CURL_TOKEN)) {
        const index = match.index ?? 0;
        if (index > lastIndex) {
            parts.push(source.slice(lastIndex, index));
        }

        if (match[1] !== undefined) {
            parts.push(
                <span key={key++} className="text-[#93C5FD]">
                    {match[1]}
                </span>,
            );
        } else if (match[2] !== undefined) {
            parts.push(
                <span key={key++} className="text-[#86EFAC]">
                    {match[2]}
                </span>,
            );
        } else if (match[3] !== undefined) {
            parts.push(
                <span key={key++} className="text-[#86EFAC]">
                    {match[3]}
                </span>,
            );
        } else if (match[4] !== undefined) {
            parts.push(
                <span key={key++} className="text-[#FBBF24]">
                    {match[4]}
                </span>,
            );
        }

        lastIndex = index + match[0].length;
    }

    if (lastIndex < source.length) {
        parts.push(source.slice(lastIndex));
    }

    return parts;
}

function headerSummary(curl: string): string | undefined {
    const headers: string[] = [];
    if (curl.includes('Authorization: Bearer')) headers.push('Authorization: Bearer');
    const contentType = curl.match(/Content-Type:\s*([^"'\s]+)/);
    if (contentType?.[1]) headers.push(`Content-Type: ${contentType[1]}`);
    return headers.length > 0 ? headers.join(' · ') : undefined;
}

export function RequestBlock({ curl, body }: { curl: string; body: string | null }) {
    const hasBody = body !== null;
    const [sample, setSample] = useState<Sample>(hasBody ? 'json' : 'curl');
    const showingJson = hasBody && sample === 'json';
    const text = showingJson && body !== null ? body : curl;

    return (
        <Well
            leading={<p className={quietClass}>Request</p>}
            language={
                hasBody ? (
                    <SampleSwitch value={sample} onChange={setSample} />
                ) : (
                    <span className="font-mono text-[11px] text-[#A1A1AA]">cURL</span>
                )
            }
            copy={{ text, label: showingJson ? 'Copy request body' : 'Copy request' }}
            note={showingJson ? headerSummary(curl) : undefined}
        >
            <pre tabIndex={0} aria-label="Request sample" className={`focus-ring ${codeClass}`}>
                <code>{showingJson ? highlightJson(text) : highlightCurl(text)}</code>
            </pre>
        </Well>
    );
}

export function ResponseBlock({
    status,
    body,
    label = 'Response',
}: {
    status: number;
    body: string | null;
    label?: string;
}) {
    return (
        <Well
            leading={
                <>
                    <span
                        className={`inline-flex items-center rounded-[5px] px-[7px] py-[2px] font-mono text-[11px] font-semibold ${statusBadgeTone(status)}`}
                    >
                        {status}
                    </span>
                    <p className={quietClass}>{label}</p>
                </>
            }
            language={body !== null ? <span className="font-mono text-[11px] text-[#A1A1AA]">JSON</span> : undefined}
            copy={body !== null ? { text: body, label: 'Copy response' } : undefined}
        >
            {body === null ? (
                <p className="px-4 py-3.5 text-[13px] text-[#A1A1AA]">Empty body</p>
            ) : (
                <pre tabIndex={0} aria-label="Response sample" className={`focus-ring ${codeClass}`}>
                    <code>{highlightJson(body)}</code>
                </pre>
            )}
        </Well>
    );
}
