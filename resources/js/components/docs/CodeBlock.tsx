import { useEffect, useState, type ReactNode } from 'react';

const focusRing = 'focus-ring';

const wellClass = 'w-full min-w-0 overflow-hidden rounded-[10px] bg-[#0f0a16] text-[#d4d4d8] dark:bg-[#09090b]';
const quietClass = 'text-xs font-medium text-[#a1a1aa]';
const codeClass = 'max-w-full min-w-0 overflow-x-auto px-4 pb-4 font-mono text-[13px] leading-relaxed text-[#d4d4d8]';

type Sample = 'curl' | 'json';

function CopyButton({ text, label }: { text: string; label: string }) {
    const [copied, setCopied] = useState(false);

    useEffect(() => {
        if (!copied) return;
        const timeout = window.setTimeout(() => setCopied(false), 2000);
        return () => window.clearTimeout(timeout);
    }, [copied]);

    return (
        <button
            type="button"
            aria-label={copied ? 'Copied' : label}
            className={`rounded-sm px-1.5 py-1 text-xs font-medium text-[#a1a1aa] hover:text-[#fafafa] ${focusRing}`}
            onClick={() => {
                if (!navigator.clipboard) return;
                void navigator.clipboard.writeText(text).then(
                    () => setCopied(true),
                    () => undefined,
                );
            }}
        >
            <span aria-live="polite">{copied ? 'Copied' : 'Copy'}</span>
        </button>
    );
}

function SampleSwitch({ value, onChange }: { value: Sample; onChange: (sample: Sample) => void }) {
    const options: { id: Sample; label: string }[] = [
        { id: 'curl', label: 'Curl' },
        { id: 'json', label: 'JSON' },
    ];

    return (
        <div role="group" aria-label="Request sample" className="flex items-center gap-0.5">
            {options.map((option) => {
                const selected = value === option.id;
                return (
                    <button
                        key={option.id}
                        type="button"
                        aria-pressed={selected}
                        className={`rounded px-1.5 py-1 text-xs font-medium ${focusRing} ${
                            selected ? 'bg-white/10 text-[#fafafa]' : 'text-[#82828c] hover:text-[#d4d4d8]'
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
    label,
    language,
    copy,
    children,
}: {
    label: string;
    language?: ReactNode;
    copy?: { text: string; label: string };
    children: ReactNode;
}) {
    return (
        <div className={wellClass}>
            <div className="flex items-center gap-3 px-4 py-2.5">
                <p className={quietClass}>{label}</p>
                <div className="ml-auto flex items-center gap-2">
                    {language}
                    {copy && <CopyButton text={copy.text} label={copy.label} />}
                </div>
            </div>
            {children}
        </div>
    );
}

export function RequestBlock({ curl, body }: { curl: string; body: string | null }) {
    const hasBody = body !== null;
    const [sample, setSample] = useState<Sample>(hasBody ? 'json' : 'curl');
    const showingJson = hasBody && sample === 'json';
    const text = showingJson && body !== null ? body : curl;

    return (
        <Well
            label="Request"
            language={
                hasBody ? (
                    <SampleSwitch value={sample} onChange={setSample} />
                ) : (
                    <span className={quietClass}>Curl</span>
                )
            }
            copy={{ text, label: showingJson ? 'Copy request body' : 'Copy request' }}
        >
            <pre tabIndex={0} aria-label="Request sample" className={`focus-ring ${codeClass}`}>
                <code>{text}</code>
            </pre>
        </Well>
    );
}

export function ResponseBlock({ status, body }: { status: number; body: string | null }) {
    return (
        <Well
            label={`Response ${status}`}
            language={body !== null ? <span className={quietClass}>JSON</span> : undefined}
            copy={body !== null ? { text: body, label: 'Copy response' } : undefined}
        >
            {body === null ? (
                <p className="px-4 pb-4 text-[13px] text-[#a1a1aa]">Empty body</p>
            ) : (
                <pre tabIndex={0} aria-label="Response sample" className={`focus-ring ${codeClass}`}>
                    <code>{body}</code>
                </pre>
            )}
        </Well>
    );
}
