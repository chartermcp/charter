import { Link } from '@inertiajs/react';

import { InlineCode } from './InlineCode';
import type { DocsField } from './types';

export type SpecRow = {
    attribute: string;
    type: string;
    required: boolean;
    description?: string | null;
    /** Element id on the object page for hash deep-links. */
    anchorId?: string;
};

const focusRing = 'rounded-sm focus-ring';

/** Map a returns/request attribute path to an object-page field anchor, or null. */
export function objectAttributeHref(objectHref: string, attribute: string): string | null {
    const path = attribute.replace(/^data\[\]\./, '');
    if (path === 'id' || path === 'type') {
        return `${objectHref}#${path}`;
    }
    if (path.startsWith('attributes.')) {
        const name = path.slice('attributes.'.length);
        if (name.length > 0 && !name.includes('.')) {
            return `${objectHref}#${name}`;
        }
    }
    return null;
}

/**
 * Anchor id for built-in object returns rows only.
 * Custom `attributes.{field}` anchors live on the Attributes table to avoid duplicate ids.
 */
function returnsAnchorId(attribute: string): string | undefined {
    if (attribute === 'id' || attribute === 'type') return attribute;
    if (attribute === 'attributes.created_at') return 'created_at';
    if (attribute === 'attributes.updated_at') return 'updated_at';
    return undefined;
}

function RequiredMark({ required }: { required: boolean }) {
    return required ? (
        <span className="inline-flex items-center rounded bg-badge-danger/12 px-1.5 py-0.5 text-[10px] font-semibold tracking-[0.06em] text-badge-danger uppercase">
            Required
        </span>
    ) : (
        <span className="text-[12px] text-faint">Optional</span>
    );
}

function AttributeName({
    attribute,
    href,
}: {
    attribute: string;
    href?: string | null;
}) {
    const code = <code className="font-mono text-[13px] break-all text-foreground">{attribute}</code>;
    if (!href) return code;

    return (
        <Link
            href={href}
            className={`underline decoration-line-strong underline-offset-2 hover:text-accent-text hover:decoration-accent ${focusRing}`}
        >
            {code}
        </Link>
    );
}

/** Shared docs table for attributes / request body / returns. */
export function SpecTable({
    title,
    summary,
    rows,
    empty,
    objectHref,
}: {
    title: string;
    summary?: string;
    rows: SpecRow[];
    empty?: string;
    /** When set, link attribute names that map to object fields. */
    objectHref?: string;
}) {
    return (
        <section className="mt-10">
            <h2 className="text-[17px] font-semibold tracking-[-0.2px] text-foreground">{title}</h2>
            {summary && (
                <p className="mt-2 text-sm leading-6 text-muted">
                    <InlineCode text={summary} />
                </p>
            )}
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
                            {rows.map((row) => {
                                const href =
                                    objectHref !== undefined
                                        ? objectAttributeHref(objectHref, row.attribute)
                                        : null;
                                return (
                                    <tr
                                        key={row.attribute}
                                        id={row.anchorId}
                                        className={`border-b border-line last:border-b-0 ${row.anchorId ? 'scroll-mt-20' : ''}`}
                                    >
                                        <td className="w-full px-4 py-3.5 align-top">
                                            <div className="min-w-0 space-y-1">
                                                <div className="flex flex-wrap items-center gap-2">
                                                    <AttributeName attribute={row.attribute} href={href} />
                                                    <span className="sm:hidden">
                                                        <RequiredMark required={row.required} />
                                                    </span>
                                                </div>
                                                {row.description?.trim() && (
                                                    <p className="text-[13px] leading-5 break-words whitespace-pre-line text-muted">
                                                        <InlineCode text={row.description} />
                                                    </p>
                                                )}
                                            </div>
                                        </td>
                                        <td className="px-4 py-3.5 align-top">
                                            <code className="font-mono text-[12px] whitespace-nowrap text-soft">{row.type}</code>
                                        </td>
                                        <td className="hidden px-4 py-3.5 align-top sm:table-cell">
                                            <RequiredMark required={row.required} />
                                        </td>
                                    </tr>
                                );
                            })}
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
                anchorId: field.name,
            }))}
            empty="This object has no custom attributes."
        />
    );
}

/** Request body attributes for create / replace / update. */
export function RequestAttributesTable({
    fields,
    objectHref,
}: {
    fields: DocsField[];
    objectHref?: string;
}) {
    if (fields.length === 0) return null;

    return (
        <SpecTable
            title="Request attributes"
            summary="Send these under `data.attributes` in the JSON:API body."
            objectHref={objectHref}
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
    objectHref,
    withAnchors = false,
}: {
    rows: ReturnRow[];
    summary?: string;
    objectHref?: string;
    /** When true (object page), attach hash targets for id/type/attributes.*. */
    withAnchors?: boolean;
}) {
    return (
        <SpecTable
            title="Returns"
            summary={summary}
            objectHref={objectHref}
            empty={summary}
            rows={rows.map((row) => ({
                ...row,
                anchorId: withAnchors ? returnsAnchorId(row.attribute) : undefined,
            }))}
        />
    );
}
