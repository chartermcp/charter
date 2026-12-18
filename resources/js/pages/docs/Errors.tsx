import { DocsLayout } from '../../components/docs/DocsLayout';
import { Code, InlineCode } from '../../components/docs/InlineCode';
import { ResponseBlock } from '../../components/docs/CodeBlock';
import { SpecTable } from '../../components/docs/FieldList';
import type { DocsErrorsProps } from '../../components/docs/types';

function statusPillTone(code: string): string {
    if (code === '422') {
        return 'bg-warning/14 text-[#9A3412] dark:text-warning';
    }
    return 'bg-badge-danger/12 text-badge-danger';
}

function extractCodes(summary: string): { prose: string; codes: string[] } {
    const match = summary.match(/\s*Codes?:\s*([a-z0-9_,\s]+)\.(.*)$/i);
    if (!match) return { prose: summary, codes: [] };
    const before = summary.slice(0, match.index ?? summary.length).trim();
    const after = (match[2] ?? '').trim();
    const codes = (match[1] ?? '')
        .split(',')
        .map((item) => item.trim())
        .filter(Boolean);
    return {
        prose: [before, after].filter(Boolean).join(' '),
        codes,
    };
}

export default function Errors({ nav, fields, statuses }: DocsErrorsProps) {
    return (
        <DocsLayout title="Errors" nav={nav} active={{ group: 'errors' }}>
            <header className="max-w-[65ch]">
                <h1 className="text-[28px] leading-[34px] font-semibold tracking-[-0.025em] text-foreground">Errors</h1>
                <p className="mt-3 text-[15px] leading-[25px] text-soft">
                    A failed request returns a JSON:API error document with{' '}
                    <Code>Content-Type: application/vnd.api+json</Code>. The HTTP status is the status of the first
                    error. One response can list several errors.
                </p>

                {statuses.length > 0 && (
                    <nav aria-label="Jump to status code" className="mt-4 flex flex-wrap items-center gap-2">
                        {statuses.map((status) => (
                            <a
                                key={status.code}
                                href={`#${status.code}`}
                                className="focus-ring inline-flex items-center gap-1.5 rounded-[7px] border border-line bg-surface px-2.5 py-1 text-[12px] font-medium text-foreground transition-colors hover:border-line-strong hover:text-accent-text"
                            >
                                <span
                                    className={`inline-flex items-center rounded px-1.5 py-px font-mono text-[11px] font-semibold ${statusPillTone(status.code)}`}
                                >
                                    {status.code}
                                </span>
                                <span className="hidden sm:inline">{status.title}</span>
                            </a>
                        ))}
                    </nav>
                )}
            </header>

            <div className="max-w-[42.5rem]">
                <SpecTable
                    title="Error document"
                    summary="Every error response uses this shape."
                    rows={fields.map((field) => ({
                        attribute: field.name,
                        type: field.type,
                        required: field.required,
                        description: field.description,
                    }))}
                />
            </div>

            <div className="mt-10 divide-y divide-line border-t border-line">
                {statuses.map((status) => {
                    const { prose, codes } = extractCodes(status.summary);
                    return (
                        <section
                            key={status.code}
                            id={status.code}
                            className="scroll-mt-20 rounded-[10px] px-2 py-8 transition-colors target:bg-accent/10 first:pt-8"
                        >
                            <div className="grid items-start gap-7 lg:grid-cols-[minmax(0,1fr)_minmax(21rem,24.75rem)] xl:grid-cols-[minmax(0,1fr)_minmax(22rem,25.5rem)] lg:gap-9">
                                <div className="min-w-0 max-w-[65ch]">
                                    <h2 className="group/heading flex items-center gap-2.5 text-[17px] font-semibold tracking-[-0.015em] text-foreground">
                                        <span
                                            className={`inline-flex items-center rounded-[6px] px-2 py-0.5 font-mono text-[12px] font-semibold ${statusPillTone(status.code)}`}
                                        >
                                            {status.code}
                                        </span>
                                        <span>{status.title}</span>
                                        <a
                                            href={`#${status.code}`}
                                            aria-label={`Link to ${status.code} ${status.title}`}
                                            className="focus-ring rounded-sm font-mono text-[13px] font-normal text-faint opacity-0 transition-opacity group-hover/heading:opacity-100 hover:text-accent-text focus:opacity-100"
                                        >
                                            #
                                        </a>
                                    </h2>
                                    <p className="mt-2.5 text-sm leading-[22px] text-muted">
                                        <InlineCode text={prose} />
                                    </p>
                                    {codes.length > 0 && (
                                        <div className="mt-3 flex flex-wrap items-center gap-1.5">
                                            {codes.map((code) => (
                                                <code
                                                    key={code}
                                                    className="rounded border border-line bg-surface px-1.5 py-0.5 font-mono text-[11px] font-medium text-foreground"
                                                >
                                                    {code}
                                                </code>
                                            ))}
                                        </div>
                                    )}
                                </div>
                                <ResponseBlock status={Number(status.code)} body={status.example} />
                            </div>
                        </section>
                    );
                })}
            </div>
        </DocsLayout>
    );
}
