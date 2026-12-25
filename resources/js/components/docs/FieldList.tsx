import { Link } from '@inertiajs/react';

import { InlineCode } from './InlineCode';
import type { DocsField } from './types';

export type SpecRow = {
    attribute: string;
    type: string;
    required: boolean;
    description?: string | null;
    sensitive?: boolean;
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

function typeTone(type: string): string {
    const normalized = type.toLowerCase();
    if (normalized.startsWith('enum') || normalized.includes('relation')) {
        return 'text-accent-text';
    }
    if (
        normalized === 'boolean' ||
        normalized === 'number' ||
        normalized === 'integer' ||
        normalized === 'object' ||
        normalized.startsWith('array')
    ) {
        return 'text-badge-post';
    }
    return 'text-muted';
}

function RequiredMark({ required }: { required: boolean }) {
    return required ? (
        <span className="inline-flex items-center rounded bg-badge-danger/12 px-1.5 py-0.5 text-[10px] font-semibold tracking-[0.05em] text-badge-danger uppercase">
            Required
        </span>
    ) : (
        <span className="text-[12px] text-faint">Optional</span>
    );
}

function SensitiveMark() {
    return (
        <span className="inline-flex items-center rounded bg-warning/14 px-1.5 py-0.5 text-[10px] font-semibold tracking-[0.05em] text-[#9A3412] uppercase dark:text-warning">
            Sensitive
        </span>
    );
}

function AttributeName({ attribute, href, anchorId }: { attribute: string; href?: string | null; anchorId?: string }) {
    const label = href ? (
        <Link
            href={href}
            className={`font-mono text-[13px] font-medium break-all text-foreground underline decoration-line-strong underline-offset-4 transition-colors hover:text-accent-text hover:decoration-accent ${focusRing}`}
        >
            {attribute}
        </Link>
    ) : (
        <code className="font-mono text-[13px] font-medium break-all text-foreground">{attribute}</code>
    );

    if (!anchorId) return label;

    return (
        <span className="group/anchor inline-flex items-center gap-1.5">
            {label}
            <a
                href={`#${anchorId}`}
                aria-label={`Link to ${attribute}`}
                className={`font-mono text-[12px] text-faint opacity-0 transition-opacity group-hover/anchor:opacity-100 hover:text-accent-text focus:opacity-100 ${focusRing}`}
            >
                #
            </a>
        </span>
    );
}

/** Shared docs table for attributes / request body / returns. */
export function SpecTable({
    title,
    summary,
    rows,
    empty,
    objectHref,
    id,
}: {
    title: string;
    summary?: string;
    rows: SpecRow[];
    empty?: string;
    /** When set, link attribute names that map to object fields. */
    objectHref?: string;
    id?: string;
}) {
    const sectionId = id ?? title.toLowerCase().replace(/[^a-z0-9]+/g, '-');

    return (
        <section id={sectionId} className="mt-9 scroll-mt-20">
            <h2 className="group/heading flex items-center gap-2 text-[17px] font-semibold tracking-[-0.015em] text-foreground">
                <span>{title}</span>
                <a
                    href={`#${sectionId}`}
                    aria-label={`Link to ${title}`}
                    className={`font-mono text-[13px] font-normal text-faint opacity-0 transition-opacity group-hover/heading:opacity-100 hover:text-accent-text focus:opacity-100 ${focusRing}`}
                >
                    #
                </a>
            </h2>
            {summary && (
                <p className="mt-1.5 max-w-[65ch] text-[13px] leading-5 text-muted">
                    <InlineCode text={summary} />
                </p>
            )}
            {rows.length === 0 ? (
                empty && <p className="mt-4 text-sm text-muted">{empty}</p>
            ) : (
                <div className="mt-3.5 rounded-[12px] border border-line bg-surface">
                    <div className="overflow-x-auto">
                        <table className="w-full border-collapse text-left text-sm">
                            <thead>
                                <tr className="border-b border-line bg-surface-subtle">
                                    <th
                                        scope="col"
                                        className="rounded-tl-[11px] px-4 py-2.5 text-[11px] font-bold tracking-[0.08em] text-muted uppercase"
                                    >
                                        Attribute
                                    </th>
                                    <th
                                        scope="col"
                                        className="px-4 py-2.5 text-[11px] font-bold tracking-[0.08em] text-muted uppercase"
                                    >
                                        Type
                                    </th>
                                    <th
                                        scope="col"
                                        className="hidden w-[92px] rounded-tr-[11px] px-4 py-2.5 text-[11px] font-bold tracking-[0.08em] text-muted uppercase sm:table-cell"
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
                                            className={`border-b border-line transition-colors last:border-b-0 ${
                                                row.anchorId ? 'scroll-mt-20 target:bg-accent/10' : ''
                                            }`}
                                        >
                                            <td className="px-4 py-3 align-top">
                                                <div className="min-w-0 space-y-1">
                                                    <div className="flex flex-wrap items-center gap-2">
                                                        <AttributeName
                                                            attribute={row.attribute}
                                                            href={href}
                                                            anchorId={row.anchorId}
                                                        />
                                                        {row.sensitive && <SensitiveMark />}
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
                                            <td className="max-w-[12rem] px-4 py-3 align-top">
                                                <code
                                                    className={`font-mono text-[12px] break-words ${typeTone(row.type)}`}
                                                >
                                                    {row.type}
                                                </code>
                                            </td>
                                            <td className="hidden px-4 py-3 align-top sm:table-cell">
                                                <RequiredMark required={row.required} />
                                            </td>
                                        </tr>
                                    );
                                })}
                            </tbody>
                        </table>
                    </div>
                </div>
            )}
        </section>
    );
}

/** Object attributes on the resource definition page. */
export function AttributeList({ fields }: { fields: DocsField[] }) {
    const masked = fields.some((field) => field.sensitive);

    return (
        <SpecTable
            title="Attributes"
            summary={
                masked
                    ? 'Fields stored on this resource under `data.attributes`. A default read masks each sensitive field as `••••••••`.'
                    : 'Fields stored on this resource under `data.attributes`.'
            }
            rows={fields.map((field) => ({
                attribute: field.name,
                type: field.type,
                required: field.required,
                sensitive: field.sensitive,
                description: field.description,
                anchorId: field.name,
            }))}
            empty="This object has no custom attributes."
        />
    );
}

/** Request body attributes for create / replace / update. */
export function RequestAttributesTable({ fields, objectHref }: { fields: DocsField[]; objectHref?: string }) {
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
                sensitive: field.sensitive,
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
