import { Link, router } from '@inertiajs/react';
import { useEffect, useMemo, useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { PageHeader } from '../../../components/console/PageHeader';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { StatusPill } from '../../../components/console/StatusPill';
import { formatResourceName } from '../../../components/console/format';
import { CheckIcon, CopyIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import { SENSITIVE_MASK } from '../../../types/console';

interface RecordFieldMeta {
    name: string;
    fieldType: string;
    displayName: string | null;
    description: string | null;
    required: boolean;
    sortable: boolean;
    searchable: boolean;
    unique: boolean;
    sensitive: boolean;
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
    revealAllowed: boolean;
    revealed: boolean;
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

// The picker has no timezone, so the form shows and reads every date in UTC, as the API returns them.
function toUtcInput(value: unknown): string {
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

function isToMany(field: RecordFieldMeta): boolean {
    return field.relationType === 'many-to-many' || field.relationType === 'one-to-many';
}

function fieldControlId(name: string): string {
    return `record-field-${name}`;
}

function relationValueId(value: unknown): string {
    if (typeof value === 'string') {
        return value.trim();
    }
    if (typeof value === 'number') {
        return String(value);
    }
    return '';
}

function findRelationOption(options: RelationOption[], id: string): RelationOption | undefined {
    return (
        options.find((option) => option.id === id) ??
        options.find((option) => option.id.toLowerCase() === id.toLowerCase())
    );
}

function mergeRelationOptions(primary: RelationOption[], extra: RelationOption[]): RelationOption[] {
    const seen = new Set(primary.map((option) => option.id.toLowerCase()));
    const merged = [...primary];
    for (const option of extra) {
        if (!seen.has(option.id.toLowerCase())) {
            seen.add(option.id.toLowerCase());
            merged.push(option);
        }
    }
    return merged;
}

function RelationPicker({
    resourceName,
    field,
    options,
    value,
    disabled,
    controlId,
    labelledBy,
    onChange,
}: {
    resourceName: string;
    field: RecordFieldMeta;
    options: RelationOption[];
    value: unknown;
    disabled: boolean;
    controlId: string;
    labelledBy: string;
    onChange: (value: unknown) => void;
}) {
    const target = field.relationResource ?? '';
    const [query, setQuery] = useState('');
    const [remote, setRemote] = useState<RelationOption[] | null>(null);
    const shown = remote ?? options;
    const isMulti = isToMany(field);

    useEffect(() => {
        const term = query.trim();
        if (!term) {
            setRemote(null);
            return;
        }

        const timer = window.setTimeout(() => {
            const params = new URLSearchParams({ target, q: term });
            void fetch(`/console/resources/${encodeURIComponent(resourceName)}/relation-options?${params}`, {
                headers: { Accept: 'application/json' },
            })
                .then((response) => (response.ok ? response.json() : { options: [] }))
                .then((body: { options?: RelationOption[] }) => {
                    setRemote(Array.isArray(body.options) ? body.options : []);
                })
                .catch(() => setRemote([]));
        }, 200);

        return () => window.clearTimeout(timer);
    }, [query, resourceName, target]);

    if (isMulti) {
        const selected = Array.isArray(value) ? value.map((item) => relationValueId(item)).filter(Boolean) : [];
        const listed = mergeRelationOptions(
            shown,
            options.filter((option) =>
                selected.some((id) => id === option.id || id.toLowerCase() === option.id.toLowerCase()),
            ),
        );
        const unlisted = selected.filter((id) => !findRelationOption(listed, id)).length;

        return (
            <div className="space-y-1.5">
                <input
                    type="search"
                    disabled={disabled}
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    placeholder={`Search ${target}`}
                    className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground disabled:opacity-60"
                />
                <div
                    role="group"
                    aria-labelledby={labelledBy}
                    className="max-h-48 space-y-1 overflow-y-auto rounded-[10px] border border-line bg-surface-subtle p-2.5"
                >
                    {listed.length === 0 ? (
                        <p className="text-[12.5px] text-muted">No {target} records available.</p>
                    ) : (
                        listed.map((opt) => {
                            const checked = selected.some(
                                (id) => id === opt.id || id.toLowerCase() === opt.id.toLowerCase(),
                            );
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
                                            onChange(next);
                                        }}
                                        className="size-4 accent-foreground"
                                    />
                                    <span className="truncate text-foreground">{opt.label}</span>
                                </label>
                            );
                        })
                    )}
                </div>
                {unlisted > 0 && (
                    <p className="text-[12px] text-muted">
                        {unlisted} linked record{unlisted === 1 ? ' is' : 's are'} not listed here and will be kept.
                    </p>
                )}
            </div>
        );
    }

    const current = relationValueId(value);
    const listed =
        current !== '' ? (findRelationOption(shown, current) ?? findRelationOption(options, current)) : undefined;
    const selectOptions = listed ? mergeRelationOptions(shown, [listed]) : shown;
    const selectValue = listed?.id ?? current;

    return (
        <div className="space-y-1.5">
            <input
                type="search"
                disabled={disabled}
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder={`Search ${target}`}
                className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground disabled:opacity-60"
            />
            <select
                id={controlId}
                disabled={disabled}
                value={selectValue}
                onChange={(event) => onChange(event.target.value)}
                className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground disabled:opacity-60"
            >
                <option value="">None ({target})</option>
                {current !== '' && !listed && <option value={current}>{current} (not listed)</option>}
                {selectOptions.map((opt) => (
                    <option key={opt.id} value={opt.id}>
                        {opt.label}
                    </option>
                ))}
            </select>
        </div>
    );
}

function fromUtcInput(value: string): string {
    return value === '' ? '' : new Date(`${value}Z`).toISOString();
}

function blankValue(field: RecordFieldMeta): unknown {
    if (field.fieldType === 'boolean') {
        return false;
    }
    return field.fieldType === 'relation' && isToMany(field) ? [] : '';
}

function toJsonDraft(raw: unknown): string {
    return raw === null || raw === undefined || raw === '' ? '' : JSON.stringify(raw, null, 2);
}

function isMask(value: unknown): boolean {
    return value === SENSITIVE_MASK;
}

function keepsCurrentSecret(
    field: RecordFieldMeta,
    mode: 'create' | 'edit',
    revealed: boolean,
    stored: unknown,
): boolean {
    if (!field.sensitive || mode !== 'edit') {
        return false;
    }
    if (stored === null || stored === undefined) {
        return false;
    }
    return !revealed || isMask(stored);
}

function usesPasswordInput(field: RecordFieldMeta, revealed: boolean): boolean {
    if (revealed) {
        return false;
    }
    return (
        field.sensitive && field.fieldType !== 'boolean' && field.fieldType !== 'enum' && field.fieldType !== 'relation'
    );
}

export default function RecordEdit({
    mode,
    resource,
    record,
    fields,
    relationOptions,
    roleAccess,
    capabilities,
    revealAllowed,
    revealed,
    errors,
}: Props) {
    // The record carries every field the role can read, so one that is missing is hidden from it.
    const isHidden = (field: RecordFieldMeta) => mode === 'edit' && !(field.name in record.attributes);

    const storedValue = (field: RecordFieldMeta): unknown =>
        record.attributes[field.name] ?? (mode === 'create' ? field.defaultValue : null);

    const initialValue = (field: RecordFieldMeta): unknown => {
        if (isHidden(field)) {
            return field.fieldType === 'json' ? '' : blankValue(field);
        }
        const value = storedValue(field);
        if (keepsCurrentSecret(field, mode, revealed, record.attributes[field.name])) {
            return field.fieldType === 'json' ? '' : blankValue(field);
        }
        if (field.sensitive && isMask(value)) {
            return field.fieldType === 'json' ? '' : blankValue(field);
        }
        return field.fieldType === 'json' ? toJsonDraft(value) : (value ?? blankValue(field));
    };

    // Only what the user changed. JSON fields hold their text. A hidden field is here once the user
    // chooses to replace it.
    const [edits, setEdits] = useState<Record<string, unknown>>({});
    const values = Object.fromEntries(
        fields.map((field) => [field.name, field.name in edits ? edits[field.name] : initialValue(field)]),
    );
    const isChanged = (field: RecordFieldMeta) =>
        field.name in edits &&
        (isHidden(field) || JSON.stringify(edits[field.name]) !== JSON.stringify(initialValue(field)));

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

    const recordTitle =
        mode === 'create'
            ? `New ${resourceTitle} record`
            : (['title', 'subject', 'name', 'slug', 'label']
                  .map((candidate) => values[candidate])
                  .find(
                      (value): value is string =>
                          typeof value === 'string' && value.trim() !== '' && value !== SENSITIVE_MASK,
                  )
                  ?.trim() ??
              record.id ??
              'Record');

    const statusValue = typeof values.status === 'string' && values.status.length > 0 ? values.status : null;

    const setFieldValue = (name: string, nextValue: unknown) => {
        setEdits((prev) => ({ ...prev, [name]: nextValue }));
    };

    const discardEdit = (name: string) => {
        setEdits((prev) => Object.fromEntries(Object.entries(prev).filter(([key]) => key !== name)));
        setJsonErrors((prev) => Object.fromEntries(Object.entries(prev).filter(([key]) => key !== name)));
    };

    // Creating sends the whole form. Saving sends only changes, so it can't overwrite a value this
    // role can't read, or one that someone else changed in the meantime.
    const fieldsToSend = fields.filter((field) => field.writable && (mode === 'create' || isChanged(field)));

    const buildPayload = (): { attributes: Record<string, unknown>; valid: boolean } => {
        const attributes: Record<string, unknown> = {};
        const nextJsonErrors: Record<string, string> = {};

        for (const field of fieldsToSend) {
            const raw = values[field.name];

            if (field.sensitive && raw === SENSITIVE_MASK) {
                continue;
            }

            if (field.fieldType === 'json') {
                const text = String(raw).trim();
                if (!text) {
                    if (field.required) {
                        nextJsonErrors[field.name] = 'JSON value is required.';
                    } else if (mode === 'edit') {
                        attributes[field.name] = null;
                    }
                } else if (field.sensitive && text === SENSITIVE_MASK) {
                    continue;
                } else {
                    try {
                        attributes[field.name] = JSON.parse(text);
                    } catch (err) {
                        nextJsonErrors[field.name] = err instanceof Error ? err.message : 'Invalid JSON';
                    }
                }
                continue;
            }

            if (field.fieldType === 'number' || field.fieldType === 'timestamp') {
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

    const nothingToSave = mode === 'edit' && fieldsToSend.length === 0;

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        if (!canSave || nothingToSave) {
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
                // Keep anything typed while the save was running.
                onSuccess: () =>
                    setEdits((prev) =>
                        Object.fromEntries(Object.entries(prev).filter(([name, value]) => value !== edits[name])),
                    ),
                onFinish: () => setProcessing(false),
            },
        );
    };

    const toggleReveal = () => {
        if (!record.id) {
            return;
        }
        router.get(
            `/console/resources/${encodeURIComponent(resource.name)}/records/${record.id}`,
            revealed ? {} : { reveal: 'true' },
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

    const apiSnippet = (() => {
        const endpoint = mode === 'create' ? `/v1/${resource.name}` : `/v1/${resource.name}/${record.id ?? ':id'}`;
        const verb = mode === 'create' ? 'POST' : 'PATCH';
        const attributes = Object.fromEntries(
            fields
                .filter((field) => !isHidden(field) || field.name in edits)
                .filter((field) => !field.sensitive || field.name in edits)
                .map((field) => [field.name, values[field.name] === SENSITIVE_MASK ? undefined : values[field.name]])
                .filter(([, value]) => value !== undefined),
        );
        const preview = JSON.stringify(
            { data: { type: resource.name, ...(record.id ? { id: record.id } : {}), attributes } },
            null,
            2,
        );
        return `curl -X ${verb} "$CHARTER_URL${endpoint}" \\\n  -H "Authorization: Bearer $TOKEN" \\\n  -H "Content-Type: application/vnd.api+json" \\\n  -d '${preview}'`;
    })();

    const copyApiSnippet = () => {
        void navigator.clipboard?.writeText(apiSnippet);
        setCopiedApi(true);
        window.setTimeout(() => setCopiedApi(false), 1500);
    };

    const renderFieldControl = (field: RecordFieldMeta) => {
        const disabled = !canSave || !field.writable;
        const val = values[field.name];
        const label = field.displayName || field.name;
        const controlId = fieldControlId(field.name);
        const labelId = `${controlId}-label`;

        const header = (
            <div className="flex items-center justify-between gap-2">
                <label id={labelId} htmlFor={controlId} className="text-[13px] font-medium text-soft">
                    {label}
                    {!field.required && <span className="ml-1.5 font-normal text-faint">Optional</span>}
                </label>
                <span className="font-mono text-[11px] text-faint">{field.name}</span>
            </div>
        );

        const helper = field.description ? <p className="text-[12px] text-muted">{field.description}</p> : null;
        const keepSecret = keepsCurrentSecret(field, mode, revealed, record.attributes[field.name]);
        const secretPlaceholder = keepSecret ? 'Leave blank to keep the current value' : undefined;

        if (isHidden(field) && !(field.name in edits)) {
            return (
                <div key={field.name} className="space-y-1.5">
                    {header}
                    <div className="flex min-h-9 flex-wrap items-center justify-between gap-2 rounded-[9px] border border-dashed border-line-strong bg-surface-subtle px-3 py-1.5">
                        <p className="text-[13px] text-muted">
                            {disabled
                                ? "Your role can't see this value."
                                : "Your role can't see this value. Saving keeps it."}
                        </p>
                        {!disabled && (
                            <button
                                type="button"
                                aria-label={`Replace ${label}`}
                                onClick={() => setFieldValue(field.name, initialValue(field))}
                                className="focus-ring rounded text-[12.5px] font-medium text-foreground hover:opacity-80"
                            >
                                Replace value
                            </button>
                        )}
                    </div>
                    {helper}
                </div>
            );
        }

        if (keepSecret && !(field.name in edits) && !usesPasswordInput(field, revealed)) {
            return (
                <div key={field.name} className="space-y-1.5">
                    {header}
                    <div className="flex min-h-9 flex-wrap items-center justify-between gap-2 rounded-[9px] border border-line-strong bg-input-bg px-3 py-1.5">
                        <p className="font-mono text-[13px] tracking-widest text-muted">{SENSITIVE_MASK}</p>
                        {!disabled && (
                            <button
                                type="button"
                                aria-label={`Replace ${label}`}
                                onClick={() => setFieldValue(field.name, blankValue(field))}
                                className="focus-ring rounded text-[12.5px] font-medium text-foreground hover:opacity-80"
                            >
                                Replace value
                            </button>
                        )}
                    </div>
                    <p className="text-[12px] text-faint">Leave this unchanged to keep the current value.</p>
                    {helper}
                </div>
            );
        }

        if (usesPasswordInput(field, revealed)) {
            const passwordValue = typeof val === 'string' || typeof val === 'number' ? String(val) : '';
            return (
                <div key={field.name} className="space-y-1.5">
                    {header}
                    <input
                        id={controlId}
                        type="password"
                        autoComplete="new-password"
                        disabled={disabled}
                        value={keepSecret && !(field.name in edits) ? '' : passwordValue}
                        placeholder={secretPlaceholder}
                        onChange={(event) => setFieldValue(field.name, event.target.value)}
                        className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground disabled:opacity-60"
                    />
                    {keepSecret && <p className="text-[12px] text-faint">Leave blank to keep the current value.</p>}
                    {helper}
                </div>
            );
        }

        switch (field.fieldType) {
            case 'text':
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <textarea
                            id={controlId}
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
                            <div
                                role="radiogroup"
                                aria-labelledby={labelId}
                                className="flex flex-wrap gap-1.5 rounded-[10px] border border-line bg-surface-subtle p-1"
                            >
                                {field.enumValues.map((option) => {
                                    const active = val === option;
                                    return (
                                        <button
                                            key={option}
                                            type="button"
                                            role="radio"
                                            aria-checked={active}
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
                                id={controlId}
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
                            <span id={labelId} className="block text-[13.5px] font-medium text-foreground">
                                {label}
                            </span>
                            {field.description && (
                                <span className="block text-[12px] text-muted">{field.description}</span>
                            )}
                        </div>
                        <button
                            type="button"
                            id={controlId}
                            role="switch"
                            aria-labelledby={labelId}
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
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <input
                            id={controlId}
                            type="datetime-local"
                            disabled={disabled}
                            max="9999-12-31T23:59"
                            value={toUtcInput(val)}
                            onChange={(event) => setFieldValue(field.name, fromUtcInput(event.target.value))}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground disabled:opacity-60"
                        />
                        <p className="text-[12px] text-faint">Date and time in UTC.</p>
                        {helper}
                    </div>
                );

            case 'number':
            case 'timestamp':
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <input
                            id={controlId}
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
                                id={controlId}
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
                const draft = String(val);
                const jsonErr = jsonErrors[field.name];
                return (
                    <div key={field.name} className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                            <label id={labelId} htmlFor={controlId} className="text-[13px] font-medium text-soft">
                                {label}
                            </label>
                            <button
                                type="button"
                                disabled={disabled}
                                onClick={() => {
                                    try {
                                        const formatted = JSON.stringify(JSON.parse(draft), null, 2);
                                        setFieldValue(field.name, formatted);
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
                            id={controlId}
                            rows={6}
                            disabled={disabled}
                            value={draft}
                            onChange={(event) => setFieldValue(field.name, event.target.value)}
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

                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <RelationPicker
                            resourceName={resource.name}
                            field={field}
                            options={options}
                            value={val}
                            disabled={disabled}
                            controlId={controlId}
                            labelledBy={labelId}
                            onChange={(next) => setFieldValue(field.name, next)}
                        />
                        {helper}
                    </div>
                );
            }

            default:
                return (
                    <div key={field.name} className="space-y-1.5">
                        {header}
                        <input
                            id={controlId}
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

    const renderField = (field: RecordFieldMeta) => {
        const replacingSecret =
            field.sensitive &&
            field.name in edits &&
            keepsCurrentSecret(field, mode, revealed, record.attributes[field.name]);
        if ((!isHidden(field) || !(field.name in edits)) && !replacingSecret) {
            return renderFieldControl(field);
        }
        const label = field.displayName || field.name;
        return (
            <div key={field.name} className="space-y-1.5">
                {renderFieldControl(field)}
                <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
                    <p className="text-badge-warning">
                        {replacingSecret
                            ? 'Saving replaces the current secret with this value.'
                            : 'Saving replaces the hidden value with this one.'}
                    </p>
                    <button
                        type="button"
                        aria-label={`Keep current ${label}`}
                        onClick={() => discardEdit(field.name)}
                        className="focus-ring rounded font-medium text-muted hover:text-foreground"
                    >
                        Keep current value
                    </button>
                </div>
            </div>
        );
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
                    {mode === 'edit' && revealAllowed && (
                        <ConsoleButton variant="secondary" size="sm" onClick={toggleReveal}>
                            {revealed ? 'Hide secrets' : 'Reveal secrets'}
                        </ConsoleButton>
                    )}
                    {canSave && (
                        <ConsoleButton
                            variant="primary"
                            size="sm"
                            type="submit"
                            form="record-editor-form"
                            processing={processing}
                            disabled={nothingToSave}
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
                            <div className="space-y-4">{group.fields.map(renderField)}</div>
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
