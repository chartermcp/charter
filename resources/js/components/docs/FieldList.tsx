import type { DocsField } from './types';

export type SpecRow = {
    attribute: string;
    type: string;
    required: boolean;
    description?: string | null;
};

function RequiredMark({ required }: { required: boolean }) {
    return required ? (
        <span className="inline-flex items-center rounded px-1.5 py-0.5 text-[10px] font-semibold tracking-[0.06em] text-accent-text uppercase bg-accent/10">
            Required
        </span>
    ) : (
        <span className="text-[12px] text-faint">Optional</span>
    );
}

/** Shared docs table for attributes / request body / returns. */
export function SpecTable({
    title,
    summary,
    rows,
    empty,
}: {
    title: string;
    summary?: string;
    rows: SpecRow[];
    empty?: string;
}) {
    return (
        <section className="mt-10">
            <h2 className="text-[17px] font-semibold tracking-[-0.2px] text-foreground">{title}</h2>
            {summary && <p className="mt-2 text-sm leading-6 text-muted">{summary}</p>}
            {rows.length === 0 ? (
                empty && <p className="mt-4 text-sm text-muted">{empty}</p>
            ) : (
                <div className="mt-5 overflow-hidden rounded-[12px] border border-line bg-surface">
                    <table className="w-full border-collapse text-left text-sm">
                        <thead>
                            <tr className="border-b border-line bg-bg/80">
                                <th
                                    scope="col"
                                    className="px-4 py-2.5 text-[11px] font-medium tracking-[0.14em] text-faint uppercase"
                                >
                                    Attribute
                                </th>
                                <th
                                    scope="col"
                                    className="px-4 py-2.5 text-[11px] font-medium tracking-[0.14em] text-faint uppercase"
                                >
                                    Type
                                </th>
                                <th
                                    scope="col"
                                    className="hidden px-4 py-2.5 text-[11px] font-medium tracking-[0.14em] text-faint uppercase sm:table-cell"
                                >
                                    Required
                                </th>
                            </tr>
                        </thead>
                        <tbody>
                            {rows.map((row) => (
                                <tr key={row.attribute} className="border-b border-line last:border-b-0">
                                    <td className="px-4 py-3.5 align-top">
                                        <div className="min-w-0 space-y-1">
                                            <div className="flex flex-wrap items-center gap-2">
                                                <code className="font-mono text-[13px] break-all text-foreground">
                                                    {row.attribute}
                                                </code>
                                                <span className="sm:hidden">
                                                    <RequiredMark required={row.required} />
                                                </span>
                                            </div>
                                            {row.description?.trim() && (
                                                <p className="text-[13px] leading-5 break-words text-muted">
                                                    {row.description}
                                                </p>
                                            )}
                                        </div>
                                    </td>
                                    <td className="px-4 py-3.5 align-top">
                                        <code className="font-mono text-[12px] break-all text-soft">{row.type}</code>
                                    </td>
                                    <td className="hidden px-4 py-3.5 align-top sm:table-cell">
                                        <RequiredMark required={row.required} />
                                    </td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </div>
            )}
        </section>
    );
}

/** Object attributes on the resource definition page. */
export function AttributeList({ fields }: { fields: DocsField[] }) {
    return (
        <SpecTable
            title="Attributes"
            summary="Fields stored on this resource."
            rows={fields.map((field) => ({
                attribute: field.name,
                type: field.type,
                required: field.required,
                description: field.description,
            }))}
            empty="This object has no custom attributes."
        />
    );
}

/** Request body attributes for create / replace / update. */
export function RequestAttributesTable({ fields }: { fields: DocsField[] }) {
    if (fields.length === 0) return null;

    return (
        <SpecTable
            title="Request attributes"
            summary="Send these under `data.attributes` in the JSON:API body."
            rows={fields.map((field) => ({
                attribute: `attributes.${field.name}`,
                type: field.type,
                required: field.required,
                description: field.description,
            }))}
        />
    );
}

export type ReturnRow = {
    attribute: string;
    type: string;
    required: boolean;
};

/** Table of types returned by an endpoint or object. */
export function ReturnsTable({
    rows,
    summary = 'A successful response includes these attributes.',
}: {
    rows: ReturnRow[];
    summary?: string;
}) {
    return <SpecTable title="Returns" summary={summary} rows={rows} empty={summary} />;
}
