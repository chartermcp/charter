import { Link, router } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { PageHeader } from '../../../components/console/PageHeader';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { StatusPill } from '../../../components/console/StatusPill';
import { formatResourceName } from '../../../components/console/format';
import { CheckIcon, CopyIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';

interface RecordFieldMeta {
    name: string;
    fieldType: string;
    displayName: string | null;
    description: string | null;
    required: boolean;
    sortable: boolean;
    searchable: boolean;
    unique: boolean;
    defaultValue: unknown;
    enumValues: string[];
    relationResource: string | null;
    relationType: string | null;
    writable: boolean;
    section: string | null;
    position: number | null;
}

interface RelationOption {
    id: string;
    label: string;
}

interface RoleAccessSummary {
    roleName: string;
    actions: string[];
}

interface Props {
    mode: 'create' | 'edit';
    resource: {
        id: string;
        name: string;
        description: string | null;
        enabled: boolean;
        readOnly: boolean;
    };
    record: {
        id: string | null;
        attributes: Record<string, unknown>;
    };
    fields: RecordFieldMeta[];
    relationOptions: Record<string, RelationOption[]>;
    roleAccess: RoleAccessSummary[];
    capabilities: {
        canRead: boolean;
        canCreate: boolean;
        canUpdate: boolean;
        canDelete: boolean;
    };
    errors?: Record<string, string>;
}

type RailTab = 'record' | 'access' | 'api';

function toInputString(value: unknown): string {
    if (typeof value === 'string') {
        return value;
    }
    if (typeof value === 'number' || typeof value === 'boolean') {
        return String(value);
    }
    return '';
}

function toDatetimeLocal(value: unknown): string {
    if (typeof value !== 'string' || !value) {
        return '';
    }
    const parsed = new Date(value);
    if (Number.isNaN(parsed.getTime())) {
        return value.slice(0, 16);
    }
    return parsed.toISOString().slice(0, 16);
}

function generateUuid(): string {
    if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
        return crypto.randomUUID();
    }
    return '00000000-0000-4000-8000-000000000000';
}

interface FieldSectionGroup {
    key: string;
    label: string;
    fields: RecordFieldMeta[];
}

function defaultFieldRank(field: RecordFieldMeta): number {
    if (['title', 'subject', 'name'].includes(field.name) && field.fieldType === 'string') {
        return 0;
    }
    if (field.fieldType === 'string') {
        return 1;
    }
    if (field.fieldType === 'text') {
        return 2;
    }
    if (field.fieldType === 'relation') {
        return 4;
    }
    return 3;
}

function buildSectionGroups(fields: RecordFieldMeta[]): FieldSectionGroup[] {
    const hasConfiguredSections = fields.some((field) => Boolean(field.section?.trim()));
    if (hasConfiguredSections) {
        const bySection = new Map<string, RecordFieldMeta[]>();
        const unsectioned: RecordFieldMeta[] = [];

        for (const field of fields) {
            const label = field.section?.trim();
            if (!label) {
                unsectioned.push(field);
                continue;
            }
            const bucket = bySection.get(label);
            if (bucket) {
                bucket.push(field);
            } else {
                bySection.set(label, [field]);
            }
        }

        const groups: FieldSectionGroup[] = Array.from(bySection.entries()).map(([label, group]) => ({
            key: `section:${label}`,
            label,
            fields: group,
        }));

        if (unsectioned.length > 0) {
            groups.push({ key: 'section:__general', label: 'General', fields: unsectioned });
        }
        return groups;
    }

    const hasExplicitPositions = fields.some((field) => field.position !== null);
    const ordered = hasExplicitPositions
        ? fields
        : [...fields].sort((a, b) => defaultFieldRank(a) - defaultFieldRank(b) || a.name.localeCompare(b.name));

    const primary = ordered.filter((field) => field.fieldType !== 'relation');
    const related = ordered.filter((field) => field.fieldType === 'relation');

    const groups: FieldSectionGroup[] = [];
    if (primary.length > 0) {
        groups.push({ key: 'default:fields', label: 'Fields', fields: primary });
    }
    if (related.length > 0) {
        groups.push({ key: 'default:related', label: 'Related', fields: related });
    }
    return groups;
}

export default function RecordEdit({
    mode,
    resource,
    record,
    fields,
    relationOptions,
    roleAccess,
    capabilities,
    errors,
}: Props) {
    const [values, setValues] = useState<Record<string, unknown>>(() => {
        const initial: Record<string, unknown> = {};
        for (const field of fields) {
            const existing = record.attributes[field.name];
            if (existing !== undefined) {
                initial[field.name] = existing;
            } else if (field.defaultValue !== null && field.defaultValue !== undefined) {
                initial[field.name] = field.defaultValue;
            } else if (field.fieldType === 'boolean') {
                initial[field.name] = false;
            } else if (
                field.fieldType === 'relation' &&
                (field.relationType === 'many-to-many' || field.relationType === 'one-to-many')
            ) {
                initial[field.name] = [];
            } else {
                initial[field.name] = '';
            }
        }
        return initial;
    });

    const [jsonDrafts, setJsonDrafts] = useState<Record<string, string>>(() => {
        const drafts: Record<string, string> = {};
        for (const field of fields) {
            if (field.fieldType === 'json') {
                const raw = record.attributes[field.name] ?? field.defaultValue;
                drafts[field.name] =
                    raw === null || raw === undefined || raw === '' ? '' : JSON.stringify(raw, null, 2);
            }
        }
        return drafts;
    });
    const [jsonErrors, setJsonErrors] = useState<Record<string, string>>({});
    const [railTab, setRailTab] = useState<RailTab>('record');
    const [processing, setProcessing] = useState(false);
    const [copiedId, setCopiedId] = useState(false);
    const [copiedApi, setCopiedApi] = useState(false);
    const [deleteOpen, setDeleteOpen] = useState(false);
    const [deleting, setDeleting] = useState(false);

    const canSave = mode === 'create' ? capabilities.canCreate : capabilities.canUpdate;

    const sectionGroups = useMemo(() => buildSectionGroups(fields), [fields]);

    const resourceTitle = formatResourceName(resource.name);

    const recordTitle = useMemo(() => {
        if (mode === 'create') {
            return `New ${resourceTitle} record`;
        }
        for (const candidate of ['title', 'subject', 'name', 'slug', 'label']) {
            const val = values[candidate];
            if (typeof val === 'string' && val.trim().length > 0) {
                return val.trim();
            }
        }
        return record.id ?? 'Record';
    }, [mode, resourceTitle, values, record.id]);

    const statusValue = typeof values.status === 'string' && values.status.length > 0 ? values.status : null;

    const setFieldValue = (name: string, nextValue: unknown) => {
        setValues((prev) => ({ ...prev, [name]: nextValue }));
    };

    const buildPayload = (): { attributes: Record<string, unknown>; valid: boolean } => {
        const attributes: Record<string, unknown> = {};
        const nextJsonErrors: Record<string, string> = {};

        for (const field of fields) {
            if (!field.writable) {
                continue;
            }
            const raw = values[field.name];

            if (field.fieldType === 'json') {
                const text = (jsonDrafts[field.name] ?? '').trim();
                if (!text) {
                    if (field.required) {
                        nextJsonErrors[field.name] = 'JSON value is required.';
                    } else if (mode === 'edit') {
                        attributes[field.name] = null;
                    }
                } else {
                    try {
                        attributes[field.name] = JSON.parse(text);
                    } catch (err) {
                        nextJsonErrors[field.name] = err instanceof Error ? err.message : 'Invalid JSON';
                    }
                }
                continue;
            }

            if (field.fieldType === 'number') {
                if (raw === '' || raw === null || raw === undefined) {
                    if (mode === 'edit') {
                        attributes[field.name] = null;
                    }
                } else {
                    attributes[field.name] = Number(raw);
                }
                continue;
            }

            if (field.fieldType === 'boolean') {
                attributes[field.name] = Boolean(raw);
                continue;
            }

            if (field.fieldType === 'datetime' || field.fieldType === 'timestamp') {
                if (typeof raw === 'string' && raw.trim().length > 0) {
                    const parsed = new Date(raw);
                    attributes[field.name] = Number.isNaN(parsed.getTime()) ? raw : parsed.toISOString();
                } else if (mode === 'edit') {
                    attributes[field.name] = null;
                }
                continue;
            }

            if (field.fieldType === 'relation') {
                if (Array.isArray(raw)) {
                    attributes[field.name] = raw;
                } else if (typeof raw === 'string' && raw.trim().length > 0) {
                    attributes[field.name] = raw.trim();
                } else if (mode === 'edit') {
                    attributes[field.name] = null;
                }
                continue;
            }

            if (raw === '' || raw === null || raw === undefined) {
                if (mode === 'edit') {
                    attributes[field.name] = null;
                }
            } else {
                attributes[field.name] = raw;
            }
        }

        setJsonErrors(nextJsonErrors);
        return { attributes, valid: Object.keys(nextJsonErrors).length === 0 };
    };

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        if (!canSave) {
            return;
        }
        const { attributes, valid } = buildPayload();
        if (!valid) {
            return;
        }
        setProcessing(true);

        const targetUrl =
            mode === 'create'
                ? `/console/resources/${encodeURIComponent(resource.name)}/records`
                : `/console/resources/${encodeURIComponent(resource.name)}/records/${record.id}`;

        const method = mode === 'create' ? 'post' : 'patch';
        router[method](
            targetUrl,
            { attributes: attributes as Record<string, never> },
            {
                preserveScroll: true,
                onFinish: () => setProcessing(false),
            },
        );
    };

    const confirmDelete = () => {
        if (!record.id) {
            return;
        }
        setDeleting(true);
        router.delete(`/console/resources/${encodeURIComponent(resource.name)}/records/${record.id}`, {
            onFinish: () => {
                setDeleting(false);
                setDeleteOpen(false);
            },
        });
    };

    const copyUuid = () => {
        if (!record.id) {
            return;
        }
        void navigator.clipboard?.writeText(record.id);
        setCopiedId(true);
        window.setTimeout(() => setCopiedId(false), 1500);
    };

    const apiSnippet = useMemo(() => {
        const endpoint = mode === 'create' ? `/v1/${resource.name}` : `/v1/${resource.name}/${record.id ?? ':id'}`;
        const verb = mode === 'create' ? 'POST' : 'PATCH';
        const preview = JSON.stringify(
            { data: { type: resource.name, ...(record.id ? { id: record.id } : {}), attributes: values } },
            null,
            2,
        );
        return `curl -X ${verb} "$CHARTER_URL${endpoint}" \\\n  -H "Authorization: Bearer $TOKEN" \\\n  -H "Content-Type: application/vnd.api+json" \\\n  -d '${preview}'`;
    }, [mode, resource.name, record.id, values]);

    const copyApiSnippet = () => {
        void navigator.clipboard?.writeText(apiSnippet);
        setCopiedApi(true);
        window.setTimeout(() => setCopiedApi(false), 1500);
    };

    const renderFieldControl = (field: RecordFieldMeta) => {
        const disabled = !canSave || !field.writable;
        const val = values[field.name];
        const label = field.displayName || field.name;

        const header = (
            <div className="flex items-center justify-between gap-2">
                <span className="text-[13px] font-medium text-soft">
                    {label}
                    {!field.required && <span className="ml-1.5 font-normal text-faint">Optional</span>}
                </span>
                <span className="font-mono text-[11px] text-faint">{field.name}</span>
            </div>
        );

        const helper = field.description ? <p className="text-[12px] text-muted">{field.description}</p> : null;

        switch (field.fieldType) {
            case 'text':
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <textarea
                            rows={5}
                            disabled={disabled}
                            value={typeof val === 'string' ? val : ''}
                            onChange={(event) => setFieldValue(field.name, event.target.value)}
                            className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3.5 py-2.5 text-[14px] leading-relaxed text-foreground disabled:opacity-60"
                        />
                        {helper}
                    </div>
                );

            case 'enum':
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        {field.enumValues.length > 0 && field.enumValues.length <= 5 ? (
                            <div className="flex flex-wrap gap-1.5 rounded-[10px] border border-line bg-surface-subtle p-1">
                                {field.enumValues.map((option) => {
                                    const active = val === option;
                                    return (
                                        <button
                                            key={option}
                                            type="button"
                                            disabled={disabled}
                                            onClick={() => setFieldValue(field.name, option)}
                                            className={`focus-ring rounded-[7px] px-3 py-1.5 font-mono text-[12.5px] font-medium transition-colors disabled:opacity-60 ${
                                                active
                                                    ? 'bg-surface text-foreground shadow-xs ring-1 ring-line'
                                                    : 'text-muted hover:text-foreground'
                                            }`}
                                        >
                                            {option}
                                        </button>
                                    );
                                })}
                            </div>
                        ) : (
                            <select
                                disabled={disabled}
                                value={typeof val === 'string' ? val : ''}
                                onChange={(event) => setFieldValue(field.name, event.target.value)}
                                className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground disabled:opacity-60"
                            >
                                <option value="">Select value...</option>
                                {field.enumValues.map((option) => (
                                    <option key={option} value={option}>
                                        {option}
                                    </option>
                                ))}
                            </select>
                        )}
                        {helper}
                    </div>
                );

            case 'boolean':
                return (
                    <div
                        key={field.name}
                        className="flex items-center justify-between gap-4 rounded-[10px] border border-line bg-surface-subtle px-4 py-3"
                    >
                        <div className="space-y-0.5">
                            <span className="block text-[13.5px] font-medium text-foreground">{label}</span>
                            {field.description && (
                                <span className="block text-[12px] text-muted">{field.description}</span>
                            )}
                        </div>
                        <button
                            type="button"
                            role="switch"
                            aria-checked={Boolean(val)}
                            disabled={disabled}
                            onClick={() => setFieldValue(field.name, !val)}
                            className={`focus-ring relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border transition-colors disabled:opacity-60 ${
                                val ? 'border-foreground bg-foreground' : 'border-line-strong bg-input-bg'
                            }`}
                        >
                            <span
                                className={`inline-block size-4 rounded-full transition-transform ${
                                    val ? 'translate-x-5.5 bg-ink' : 'translate-x-1 bg-muted'
                                }`}
                            />
                        </button>
                    </div>
                );

            case 'datetime':
            case 'timestamp':
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <input
                            type="datetime-local"
                            disabled={disabled}
                            value={toDatetimeLocal(val)}
                            onChange={(event) => setFieldValue(field.name, event.target.value)}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground disabled:opacity-60"
                        />
                        {helper}
                    </div>
                );

            case 'number':
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <input
                            type="number"
                            step="any"
                            disabled={disabled}
                            value={toInputString(val)}
                            onChange={(event) => setFieldValue(field.name, event.target.value)}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13.5px] text-foreground disabled:opacity-60"
                        />
                        {helper}
                    </div>
                );

            case 'uuid':
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <div className="flex gap-2">
                            <input
                                type="text"
                                disabled={disabled}
                                value={typeof val === 'string' ? val : ''}
                                onChange={(event) => setFieldValue(field.name, event.target.value)}
                                placeholder="00000000-0000-4000-8000-000000000000"
                                className="focus-ring h-9 flex-1 rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground disabled:opacity-60"
                            />
                            <ConsoleButton
                                variant="secondary"
                                size="sm"
                                disabled={disabled}
                                onClick={() => setFieldValue(field.name, generateUuid())}
                            >
                                Generate
                            </ConsoleButton>
                        </div>
                        {helper}
                    </div>
                );

            case 'json': {
                const draft = jsonDrafts[field.name] ?? '';
                const jsonErr = jsonErrors[field.name];
                return (
                    <div key={field.name} className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                            <span className="text-[13px] font-medium text-soft">{label}</span>
                            <button
                                type="button"
                                disabled={disabled}
                                onClick={() => {
                                    try {
                                        const formatted = JSON.stringify(JSON.parse(draft), null, 2);
                                        setJsonDrafts((prev) => ({ ...prev, [field.name]: formatted }));
                                        setJsonErrors((prev) => {
                                            const copy = { ...prev };
                                            delete copy[field.name];
                                            return copy;
                                        });
                                    } catch (err) {
                                        setJsonErrors((prev) => ({
                                            ...prev,
                                            [field.name]: err instanceof Error ? err.message : 'Invalid JSON',
                                        }));
                                    }
                                }}
                                className="text-[12px] font-medium text-muted hover:text-foreground disabled:opacity-40"
                            >
                                Format JSON
                            </button>
                        </div>
                        <textarea
                            rows={6}
                            disabled={disabled}
                            value={draft}
                            onChange={(event) =>
                                setJsonDrafts((prev) => ({ ...prev, [field.name]: event.target.value }))
                            }
                            placeholder='{ "key": "value" }'
                            className={`focus-ring w-full rounded-[9px] border bg-code-bg p-3 font-mono text-[12.5px] leading-relaxed text-foreground disabled:opacity-60 ${
                                jsonErr ? 'border-danger' : 'border-line-strong'
                            }`}
                        />
                        {jsonErr && <p className="text-[12px] text-danger">{jsonErr}</p>}
                        {helper}
                    </div>
                );
            }

            case 'relation': {
                const target = field.relationResource ?? '';
                const options = relationOptions[target] ?? [];
                const isMulti = field.relationType === 'many-to-many' || field.relationType === 'one-to-many';

                if (isMulti) {
                    const selected = Array.isArray(val) ? (val as string[]) : [];
                    return (
                        <div key={field.name} className="space-y-1.5">
                            {header}
                            <div className="max-h-48 space-y-1 overflow-y-auto rounded-[10px] border border-line bg-surface-subtle p-2.5">
                                {options.length === 0 ? (
                                    <p className="text-[12.5px] text-muted">No {target} records available.</p>
                                ) : (
                                    options.map((opt) => {
                                        const checked = selected.includes(opt.id);
                                        return (
                                            <label
                                                key={opt.id}
                                                className="flex items-center gap-2.5 rounded-[7px] px-2 py-1.5 text-[13px] hover:bg-surface"
                                            >
                                                <input
                                                    type="checkbox"
                                                    disabled={disabled}
                                                    checked={checked}
                                                    onChange={() => {
                                                        const next = checked
                                                            ? selected.filter((id) => id !== opt.id)
                                                            : [...selected, opt.id];
                                                        setFieldValue(field.name, next);
                                                    }}
                                                    className="size-4 accent-foreground"
                                                />
                                                <span className="truncate text-foreground">{opt.label}</span>
                                            </label>
                                        );
                                    })
                                )}
                            </div>
                            {helper}
                        </div>
                    );
                }

                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <select
                            disabled={disabled}
                            value={typeof val === 'string' ? val : ''}
                            onChange={(event) => setFieldValue(field.name, event.target.value)}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground disabled:opacity-60"
                        >
                            <option value="">None ({target})</option>
                            {options.map((opt) => (
                                <option key={opt.id} value={opt.id}>
                                    {opt.label}
                                </option>
                            ))}
                        </select>
                        {helper}
                    </div>
                );
            }

            default:
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <input
                            type="text"
                            disabled={disabled}
                            value={toInputString(val)}
                            onChange={(event) => setFieldValue(field.name, event.target.value)}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[14px] text-foreground disabled:opacity-60"
                        />
                        {helper}
                    </div>
                );
        }
    };

    const writableCount = fields.filter((field) => field.writable).length;

    return (
        <ConsoleLayout
            title={recordTitle}
            breadcrumbs={[
                { label: 'Resources', href: '/console/resources' },
                { label: resourceTitle, href: `/console/resources/${encodeURIComponent(resource.name)}/records` },
                { label: 'Records', href: `/console/resources/${encodeURIComponent(resource.name)}/records` },
                { label: mode === 'create' ? 'New' : (record.id?.slice(0, 8) ?? 'Edit'), mono: mode === 'edit' },
            ]}
            topBarActions={
                <>
                    <Link
                        href={`/console/resources/${encodeURIComponent(resource.name)}/records`}
                        className="focus-ring inline-flex h-8 items-center rounded-[8px] border border-line bg-surface px-3 text-[13px] font-medium text-foreground hover:bg-surface-subtle"
                    >
                        Back to list
                    </Link>
                    {canSave && (
                        <ConsoleButton
                            variant="primary"
                            size="sm"
                            type="submit"
                            form="record-editor-form"
                            processing={processing}
                        >
                            {mode === 'create' ? 'Create record' : 'Save changes'}
                        </ConsoleButton>
                    )}
                </>
            }
        >
            <PageHeader
                title={recordTitle}
                badges={
                    <>
                        {statusValue && (
                            <StatusPill
                                label={statusValue}
                                tone={statusValue === 'published' ? 'published' : 'neutral'}
                                dot={statusValue === 'published'}
                            />
                        )}
                        {record.id && (
                            <button
                                type="button"
                                onClick={copyUuid}
                                className="focus-ring inline-flex items-center gap-1.5 rounded-full border border-line bg-surface-subtle px-2.5 py-0.5 font-mono text-[11.5px] text-muted hover:text-foreground"
                            >
                                <span>{recordTitle === record.id ? 'Copy ID' : record.id}</span>
                                {copiedId ? (
                                    <CheckIcon className="size-3 text-success" />
                                ) : (
                                    <CopyIcon className="size-3" />
                                )}
                            </button>
                        )}
                        {resource.readOnly && <StatusPill label="Read-only" tone="readonly" />}
                    </>
                }
            />

            {errors?.record && (
                <div
                    role="alert"
                    className="mt-5 rounded-[10px] border border-danger/35 bg-danger/10 px-4 py-3 text-[13.5px] text-danger"
                >
                    {errors.record}
                </div>
            )}

            <div className="mt-6 grid grid-cols-1 items-start gap-6 lg:grid-cols-[minmax(0,1fr)_320px]">
                {/* Editorial form */}
                <form id="record-editor-form" onSubmit={submit} className="space-y-6">
                    {sectionGroups.map((group) => (
                        <section key={group.key} className="space-y-4 rounded-[14px] border border-line bg-surface p-6">
                            <h2 className="text-[12px] font-semibold tracking-[0.04em] text-faint uppercase">
                                {group.label}
                            </h2>
                            <div className="space-y-4">{group.fields.map(renderFieldControl)}</div>
                        </section>
                    ))}

                    {fields.length === 0 && (
                        <div className="rounded-[14px] border border-line bg-surface p-8 text-center text-[13.5px] text-muted">
                            This resource has no fields attached yet. Attach fields in{' '}
                            <Link
                                href={`/console/resources/${encodeURIComponent(resource.name)}`}
                                className="text-foreground underline"
                            >
                                Schema
                            </Link>{' '}
                            first.
                        </div>
                    )}

                    {mode === 'edit' && capabilities.canDelete && (
                        <div className="flex items-center justify-between rounded-[14px] border border-danger/30 bg-surface px-5 py-4">
                            <div>
                                <p className="text-[13.5px] font-medium text-foreground">Soft Delete record</p>
                                <p className="text-[12.5px] text-muted">
                                    Removes this record from live API queries while keeping its audit trail.
                                </p>
                            </div>
                            <ConsoleButton variant="danger" size="sm" onClick={() => setDeleteOpen(true)}>
                                Soft Delete
                            </ConsoleButton>
                        </div>
                    )}
                </form>

                {/* Calm tabbed right rail: Record | Access | API */}
                <aside className="space-y-4 rounded-[14px] border border-line bg-surface p-4 lg:sticky lg:top-20">
                    <SegmentedControl className="w-full justify-between">
                        <SegmentedTab
                            label="Record"
                            active={railTab === 'record'}
                            onClick={() => setRailTab('record')}
                        />
                        <SegmentedTab
                            label="Access"
                            active={railTab === 'access'}
                            onClick={() => setRailTab('access')}
                        />
                        <SegmentedTab label="API" active={railTab === 'api'} onClick={() => setRailTab('api')} />
                    </SegmentedControl>

                    {railTab === 'record' && (
                        <dl className="space-y-3 text-[13px]">
                            <div className="flex items-center justify-between border-b border-line pb-2.5">
                                <dt className="text-muted">Resource</dt>
                                <dd className="font-mono text-foreground">{resource.name}</dd>
                            </div>
                            <div className="flex items-center justify-between border-b border-line pb-2.5">
                                <dt className="text-muted">Writable fields</dt>
                                <dd className="font-mono text-foreground">
                                    {writableCount} of {fields.length}
                                </dd>
                            </div>
                            {typeof record.attributes.created_at === 'string' && (
                                <div className="flex items-center justify-between border-b border-line pb-2.5">
                                    <dt className="text-muted">Created</dt>
                                    <dd className="font-mono text-[12px] text-soft">{record.attributes.created_at}</dd>
                                </div>
                            )}
                            {typeof record.attributes.updated_at === 'string' && (
                                <div className="flex items-center justify-between">
                                    <dt className="text-muted">Updated</dt>
                                    <dd className="font-mono text-[12px] text-soft">{record.attributes.updated_at}</dd>
                                </div>
                            )}
                        </dl>
                    )}

                    {railTab === 'access' && (
                        <div className="space-y-3 text-[13px]">
                            <p className="text-[12.5px] leading-relaxed text-muted">
                                Roles with active grants on{' '}
                                <span className="font-mono text-foreground">{resource.name}</span>:
                            </p>
                            {roleAccess.length === 0 ? (
                                <p className="text-[12.5px] text-faint">No role grants configured yet.</p>
                            ) : (
                                <ul className="space-y-2">
                                    {roleAccess.map((entry) => (
                                        <li
                                            key={entry.roleName}
                                            className="flex items-center justify-between rounded-[8px] border border-line bg-surface-subtle px-3 py-2"
                                        >
                                            <span className="font-mono text-[12.5px] font-medium text-foreground">
                                                {entry.roleName}
                                            </span>
                                            <span className="font-mono text-[11.5px] text-muted">
                                                {entry.actions.join(', ')}
                                            </span>
                                        </li>
                                    ))}
                                </ul>
                            )}
                            <Link
                                href="/console/permissions"
                                className="inline-block text-[12.5px] font-medium text-foreground underline decoration-line-strong underline-offset-4 hover:decoration-foreground"
                            >
                                Manage Roles &amp; Permissions
                            </Link>
                        </div>
                    )}

                    {railTab === 'api' && (
                        <div className="space-y-2.5">
                            <div className="flex items-center justify-between">
                                <span className="font-mono text-[11.5px] text-muted">
                                    /v1/{resource.name}
                                    {record.id ? `/${record.id.slice(0, 8)}…` : ''}
                                </span>
                                <button
                                    type="button"
                                    onClick={copyApiSnippet}
                                    className="inline-flex items-center gap-1 text-[12px] font-medium text-muted hover:text-foreground"
                                >
                                    {copiedApi ? (
                                        <>
                                            <CheckIcon className="size-3.5 text-success" />
                                            Copied
                                        </>
                                    ) : (
                                        <>
                                            <CopyIcon className="size-3.5" />
                                            Copy
                                        </>
                                    )}
                                </button>
                            </div>
                            <pre className="max-h-72 overflow-auto rounded-[9px] border border-line bg-code-bg p-3 font-mono text-[11.5px] leading-relaxed text-soft">
                                {apiSnippet}
                            </pre>
                        </div>
                    )}
                </aside>
            </div>

            <ConfirmDialog
                open={deleteOpen}
                onClose={() => setDeleteOpen(false)}
                onConfirm={confirmDelete}
                title="Soft Delete record?"
                targetLabel={record.id ? `${resource.name}/${record.id}` : ''}
                description="This record will no longer be returned by /v1 API queries or Console listings."
                confirmLabel="Soft Delete"
                processing={deleting}
            />
        </ConsoleLayout>
    );
}
