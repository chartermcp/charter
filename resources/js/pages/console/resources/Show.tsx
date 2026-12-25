import { Link, router, useForm } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { FilterInput } from '../../../components/console/FilterInput';
import { PageHeader } from '../../../components/console/PageHeader';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { StatusPill } from '../../../components/console/StatusPill';
import { formatResourceName } from '../../../components/console/format';
import { AlertTriangleIcon, PlusIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { BindingDto, ResourceDetailDto } from '../../../types/console';

interface AvailableField {
    id: string;
    name: string;
    fieldType: string;
    displayName: string | null;
    enumValues: string[] | null;
    sensitive: boolean;
}

interface Props {
    resource: ResourceDetailDto;
    bindings: BindingDto[];
    availableFields: AvailableField[];
}

function formatDefault(value: unknown): string {
    if (value === null || value === undefined) {
        return '';
    }
    if (typeof value === 'string') {
        return value;
    }
    if (typeof value === 'boolean' || typeof value === 'number') {
        return String(value);
    }
    return JSON.stringify(value);
}

export default function ResourceShow({ resource, bindings, availableFields }: Props) {
    const [search, setSearch] = useState('');
    const [editing, setEditing] = useState<BindingDto | null>(null);
    const [showAdvancedJson, setShowAdvancedJson] = useState(false);
    const [attachOpen, setAttachOpen] = useState(false);
    const [newResourceOpen, setNewResourceOpen] = useState(false);
    const [detachTarget, setDetachTarget] = useState<BindingDto | null>(null);
    const [detaching, setDetaching] = useState(false);
    const [reordering, setReordering] = useState(false);

    const editForm = useForm({
        display_name: '',
        description: '',
        enum_values: [] as string[],
        required: false,
        sortable: false,
        searchable: false,
        unique: false,
        default_value: '',
        validations_json: '',
        section: '',
        position: '',
    });

    const attachForm = useForm({
        field_name: availableFields[0]?.name ?? '',
        required: false,
        sortable: false,
        searchable: false,
        unique: false,
        default_value: '',
        validations_json: '',
        section: '',
        position: '',
    });

    const newResourceForm = useForm({
        name: '',
        description: '',
        enabled: true,
        read_only: false,
        allow_anonymous_access: false,
    });

    const existingSections = useMemo(() => {
        const seen = new Set<string>();
        const list: string[] = [];
        for (const binding of bindings) {
            const label = binding.section?.trim();
            if (label && !seen.has(label)) {
                seen.add(label);
                list.push(label);
            }
        }
        return list;
    }, [bindings]);

    const filteredBindings = useMemo(() => {
        const query = search.trim().toLowerCase();
        if (!query) {
            return bindings;
        }
        return bindings.filter(
            (binding) =>
                binding.name.toLowerCase().includes(query) ||
                binding.fieldType.toLowerCase().includes(query) ||
                (binding.displayName && binding.displayName.toLowerCase().includes(query)) ||
                (binding.section && binding.section.toLowerCase().includes(query)),
        );
    }, [bindings, search]);

    const parseOptionalInt = (raw: string): number | null => {
        const trimmed = raw.trim();
        if (!trimmed) {
            return null;
        }
        const parsed = Number.parseInt(trimmed, 10);
        return Number.isNaN(parsed) ? null : parsed;
    };

    const openEdit = (binding: BindingDto) => {
        setEditing(binding);
        setShowAdvancedJson(Boolean(binding.validations));
        editForm.setData({
            display_name: binding.displayName ?? '',
            description: binding.description ?? '',
            enum_values: binding.enumValues ?? [],
            required: binding.required,
            sortable: binding.sortable,
            searchable: binding.searchable,
            unique: binding.unique,
            default_value: formatDefault(binding.defaultValue),
            validations_json: binding.validations ? JSON.stringify(binding.validations, null, 2) : '',
            section: binding.section ?? '',
            position: binding.position !== null ? String(binding.position) : '',
        });
        editForm.clearErrors();
    };

    const moveBinding = (index: number, delta: -1 | 1) => {
        const targetIndex = index + delta;
        if (reordering || targetIndex < 0 || targetIndex >= bindings.length) {
            return;
        }
        const next = [...bindings];
        const [moved] = next.splice(index, 1);
        next.splice(targetIndex, 0, moved);

        setReordering(true);
        router.patch(
            `/console/resources/${encodeURIComponent(resource.name)}/layout`,
            {
                fields: next.map((binding, position) => ({
                    field_name: binding.name,
                    section: binding.section,
                    position,
                })),
            },
            {
                preserveScroll: true,
                onFinish: () => setReordering(false),
            },
        );
    };

    const submitEdit = (event: React.FormEvent) => {
        event.preventDefault();
        if (!editing) {
            return;
        }
        editForm.transform((data) => ({
            ...data,
            sortable: editSensitive ? false : data.sortable,
            searchable: editSensitive ? false : data.searchable,
            unique: editSensitive ? false : data.unique,
            section: data.section.trim() || null,
            position: parseOptionalInt(data.position),
        }));
        editForm.patch(
            `/console/resources/${encodeURIComponent(resource.name)}/fields/${encodeURIComponent(editing.name)}`,
            {
                preserveScroll: true,
                onSuccess: () => setEditing(null),
            },
        );
    };

    const submitAttach = (event: React.FormEvent) => {
        event.preventDefault();
        attachForm.transform((data) => ({
            ...data,
            sortable: attachSensitive ? false : data.sortable,
            searchable: attachSensitive ? false : data.searchable,
            unique: attachSensitive ? false : data.unique,
            section: data.section.trim() || null,
            position: parseOptionalInt(data.position),
        }));
        attachForm.post(`/console/resources/${encodeURIComponent(resource.name)}/fields`, {
            preserveScroll: true,
            onSuccess: () => {
                setAttachOpen(false);
                attachForm.reset();
            },
        });
    };

    const submitNewResource = (event: React.FormEvent) => {
        event.preventDefault();
        newResourceForm.post('/console/resources', {
            onSuccess: () => {
                setNewResourceOpen(false);
                newResourceForm.reset();
            },
        });
    };

    const confirmDetach = () => {
        if (!detachTarget) {
            return;
        }
        setDetaching(true);
        router.delete(
            `/console/resources/${encodeURIComponent(resource.name)}/fields/${encodeURIComponent(detachTarget.name)}`,
            {
                preserveScroll: true,
                onFinish: () => {
                    setDetaching(false);
                    setDetachTarget(null);
                    setEditing(null);
                },
            },
        );
    };

    const selectedAttachField = availableFields.find((field) => field.name === attachForm.data.field_name);
    const attachSensitive = Boolean(selectedAttachField?.sensitive);
    const editSensitive = Boolean(editing?.sensitive);
    const sharedAcrossMultiple = editing ? editing.usedBy.length > 1 : false;

    const resourceTitle = formatResourceName(resource.name);

    return (
        <ConsoleLayout
            title={resourceTitle}
            breadcrumbs={[{ label: 'Resources', href: '/console/resources' }, { label: resourceTitle }]}
            topBarActions={
                <>
                    <ConsoleButton variant="secondary" size="sm" onClick={() => setNewResourceOpen(true)}>
                        <PlusIcon className="size-3.5" />
                        New resource
                    </ConsoleButton>
                    <ConsoleButton
                        variant="primary"
                        size="sm"
                        disabled={availableFields.length === 0}
                        onClick={() => {
                            attachForm.setData('field_name', availableFields[0]?.name ?? '');
                            setAttachOpen(true);
                        }}
                    >
                        <PlusIcon className="size-3.5" />
                        Attach field
                    </ConsoleButton>
                </>
            }
        >
            <PageHeader
                title={resourceTitle}
                badges={
                    <>
                        <StatusPill
                            label={resource.enabled ? 'enabled' : 'disabled'}
                            tone={resource.enabled ? 'enabled' : 'disabled'}
                            dot
                        />
                        <span className="rounded-full border border-line bg-surface-subtle px-2.5 py-0.5 font-mono text-[11.5px] text-muted">
                            /v1/{resource.name}
                        </span>
                        {resource.readOnly && <StatusPill label="Read-only" tone="readonly" />}
                    </>
                }
                subtitle={resource.description || 'Manage attached fields, defaults, and per-resource binding rules.'}
            />

            <div className="mt-5 flex flex-wrap items-center justify-between gap-3">
                <SegmentedControl>
                    <SegmentedTab
                        label="Records"
                        count={resource.recordCount}
                        active={false}
                        href={`/console/resources/${encodeURIComponent(resource.name)}/records`}
                    />
                    <SegmentedTab
                        label="Schema"
                        count={bindings.length}
                        active
                        href={`/console/resources/${encodeURIComponent(resource.name)}`}
                    />
                    <SegmentedTab
                        label="Settings"
                        active={false}
                        href={`/console/resources/${encodeURIComponent(resource.name)}/settings`}
                    />
                </SegmentedControl>

                <FilterInput
                    value={search}
                    onChange={setSearch}
                    placeholder="Filter fields..."
                    className="w-full sm:w-64"
                />
            </div>

            <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                {filteredBindings.length === 0 ? (
                    <div className="px-6 py-14 text-center">
                        <p className="text-[14px] font-medium text-foreground">
                            {bindings.length === 0 ? 'No fields attached yet' : 'No fields match your filter'}
                        </p>
                        <p className="mt-1 text-[13px] text-muted">
                            {bindings.length === 0
                                ? 'Attach shared fields to define this resource schema.'
                                : 'Try clearing the filter or search by field type.'}
                        </p>
                        {bindings.length === 0 && (
                            <div className="mt-4 flex justify-center gap-2">
                                {availableFields.length > 0 ? (
                                    <ConsoleButton variant="primary" size="sm" onClick={() => setAttachOpen(true)}>
                                        <PlusIcon className="size-3.5" />
                                        Attach field
                                    </ConsoleButton>
                                ) : (
                                    <Link
                                        href="/console/fields"
                                        className="focus-ring inline-flex h-8 items-center rounded-[8px] bg-foreground px-3 text-[13px] font-medium text-ink"
                                    >
                                        Create fields
                                    </Link>
                                )}
                            </div>
                        )}
                    </div>
                ) : (
                    <table className="w-full border-collapse text-left text-[13.5px]">
                        <thead>
                            <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                {!search.trim() && bindings.length > 1 && (
                                    <th className="w-16 py-2.5 pl-3 pr-1 font-medium">Order</th>
                                )}
                                <th className="py-2.5 pl-4 pr-3 font-medium">Field</th>
                                <th className="py-2.5 pr-3 font-medium">Type</th>
                                <th className="py-2.5 pr-3 font-medium">Section</th>
                                <th className="py-2.5 pr-3 font-medium">Attributes</th>
                                <th className="py-2.5 pr-3 font-medium">Default</th>
                                <th className="py-2.5 pr-4 text-right font-medium">Shared</th>
                            </tr>
                        </thead>
                        <tbody>
                            {filteredBindings.map((binding, index) => {
                                const exceptions: string[] = [];
                                if (binding.searchable) exceptions.push('searchable');
                                if (binding.unique) exceptions.push('unique');
                                if (binding.sortable) exceptions.push('sortable');
                                if (binding.sensitive) exceptions.push('sensitive');
                                if (!binding.required) exceptions.push('optional');

                                const defaultDisplay = formatDefault(binding.defaultValue);
                                const canReorder = !search.trim() && bindings.length > 1;

                                return (
                                    <tr
                                        key={binding.fieldId}
                                        onClick={() => openEdit(binding)}
                                        className="cursor-pointer border-b border-line last:border-b-0 transition-colors hover:bg-surface-subtle/70"
                                    >
                                        {canReorder && (
                                            <td
                                                className="py-3 pl-3 pr-1 whitespace-nowrap"
                                                onClick={(event) => event.stopPropagation()}
                                            >
                                                <div className="inline-flex items-center gap-0.5">
                                                    <button
                                                        type="button"
                                                        disabled={reordering || index === 0}
                                                        onClick={() => moveBinding(index, -1)}
                                                        aria-label={`Move ${binding.name} up`}
                                                        className="focus-ring inline-flex size-6 items-center justify-center rounded-[6px] text-[12px] text-muted transition-colors hover:bg-surface-subtle hover:text-foreground disabled:pointer-events-none disabled:opacity-25"
                                                    >
                                                        ↑
                                                    </button>
                                                    <button
                                                        type="button"
                                                        disabled={reordering || index === bindings.length - 1}
                                                        onClick={() => moveBinding(index, 1)}
                                                        aria-label={`Move ${binding.name} down`}
                                                        className="focus-ring inline-flex size-6 items-center justify-center rounded-[6px] text-[12px] text-muted transition-colors hover:bg-surface-subtle hover:text-foreground disabled:pointer-events-none disabled:opacity-25"
                                                    >
                                                        ↓
                                                    </button>
                                                </div>
                                            </td>
                                        )}

                                        <td className="py-3 pl-4 pr-3">
                                            <div className="flex items-center gap-2">
                                                <span className="font-mono text-[13px] font-medium text-foreground">
                                                    {binding.name}
                                                </span>
                                                {binding.displayName && (
                                                    <span className="text-[12.5px] text-muted">
                                                        {binding.displayName}
                                                    </span>
                                                )}
                                                {binding.sensitive && (
                                                    <span className="rounded-[6px] border border-line bg-surface-subtle px-1.5 py-0.5 text-[11px] text-muted">
                                                        sensitive
                                                    </span>
                                                )}
                                            </div>
                                            {binding.description && (
                                                <p className="mt-0.5 line-clamp-1 text-[12px] text-faint">
                                                    {binding.description}
                                                </p>
                                            )}
                                        </td>

                                        <td className="py-3 pr-3 whitespace-nowrap">
                                            <span className="rounded-[6px] border border-line bg-surface-subtle px-2 py-0.5 font-mono text-[11.5px] text-soft">
                                                {binding.fieldType}
                                            </span>
                                        </td>

                                        <td className="py-3 pr-3 whitespace-nowrap">
                                            {binding.section ? (
                                                <span className="rounded-[6px] border border-line bg-surface-subtle px-2 py-0.5 text-[11.5px] text-soft">
                                                    {binding.section}
                                                </span>
                                            ) : (
                                                <span className="text-[12px] text-faint">—</span>
                                            )}
                                        </td>

                                        <td className="py-3 pr-3">
                                            <div className="flex flex-wrap items-center gap-1.5">
                                                {exceptions.map((tag) => (
                                                    <span
                                                        key={tag}
                                                        className="text-[12px] text-muted after:ml-1.5 after:text-line-strong after:content-['·'] last:after:content-none"
                                                    >
                                                        {tag}
                                                    </span>
                                                ))}
                                            </div>
                                        </td>

                                        <td className="py-3 pr-3 whitespace-nowrap">
                                            {defaultDisplay ? (
                                                <span className="font-mono text-[12px] text-soft">
                                                    {defaultDisplay}
                                                </span>
                                            ) : (
                                                <span className="text-[12px] text-faint">—</span>
                                            )}
                                        </td>

                                        <td className="py-3 pr-4 text-right whitespace-nowrap font-mono text-[12px] text-faint">
                                            {binding.usedBy.length > 1
                                                ? `${binding.usedBy.length} resources`
                                                : '1 resource'}
                                        </td>
                                    </tr>
                                );
                            })}
                        </tbody>
                    </table>
                )}
            </div>

            {/* Edit Binding SlideOverDrawer (Shared field vs On resource) */}
            <SlideOverDrawer
                open={Boolean(editing)}
                onClose={() => setEditing(null)}
                title={editing?.name ?? ''}
                monoTitle
                badge={
                    editing && (
                        <span className="rounded-[6px] border border-line bg-surface-subtle px-2 py-0.5 font-mono text-[11px] text-soft">
                            {editing.fieldType}
                        </span>
                    )
                }
                subtitle={editing ? `Field binding on ${resourceTitle}` : undefined}
                footer={
                    editing && (
                        <>
                            <ConsoleButton variant="danger" size="sm" onClick={() => setDetachTarget(editing)}>
                                Detach from {resource.name}
                            </ConsoleButton>
                            <div className="flex items-center gap-2">
                                <ConsoleButton variant="secondary" size="sm" onClick={() => setEditing(null)}>
                                    Cancel
                                </ConsoleButton>
                                <ConsoleButton
                                    variant="primary"
                                    size="sm"
                                    type="submit"
                                    form="edit-binding-form"
                                    processing={editForm.processing}
                                >
                                    Save changes
                                </ConsoleButton>
                            </div>
                        </>
                    )
                }
            >
                {editing && (
                    <form id="edit-binding-form" onSubmit={submitEdit} className="space-y-6">
                        {/* Section 1: Shared field */}
                        <section className="space-y-3.5">
                            <div className="flex items-center justify-between">
                                <h3 className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">
                                    Shared field
                                </h3>
                                <Link
                                    href="/console/fields"
                                    className="text-[12px] font-medium text-muted underline decoration-line-strong underline-offset-4 hover:text-foreground"
                                >
                                    Used by {editing.usedBy.length}{' '}
                                    {editing.usedBy.length === 1 ? 'resource' : 'resources'}
                                </Link>
                            </div>

                            {sharedAcrossMultiple && (
                                <div className="flex items-start gap-2.5 rounded-[10px] border border-warning/35 bg-warning/10 px-3.5 py-2.5 text-[12.5px] leading-relaxed text-foreground">
                                    <AlertTriangleIcon className="mt-0.5 size-4 shrink-0 text-warning" />
                                    <span>
                                        Changes to display name, description, or options apply across{' '}
                                        <span className="font-mono">{editing.usedBy.join(', ')}</span>.
                                    </span>
                                </div>
                            )}

                            <label className="block space-y-1.5 text-[13px]">
                                <span className="font-medium text-soft">Display name</span>
                                <input
                                    type="text"
                                    value={editForm.data.display_name}
                                    onChange={(event) => editForm.setData('display_name', event.target.value)}
                                    placeholder={editing.name}
                                    className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                                />
                                {editForm.errors.display_name && (
                                    <span className="block text-[12px] text-danger">
                                        {editForm.errors.display_name}
                                    </span>
                                )}
                            </label>

                            <label className="block space-y-1.5 text-[13px]">
                                <span className="font-medium text-soft">Description</span>
                                <textarea
                                    rows={2}
                                    value={editForm.data.description}
                                    onChange={(event) => editForm.setData('description', event.target.value)}
                                    placeholder="Help text shown to editors and API consumers"
                                    className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3 py-2 text-[13.5px] text-foreground"
                                />
                            </label>

                            {editing.fieldType === 'enum' && (
                                <label className="block space-y-1.5 text-[13px]">
                                    <span className="font-medium text-soft">Allowed values (comma-separated)</span>
                                    <input
                                        type="text"
                                        value={editForm.data.enum_values.join(', ')}
                                        onChange={(event) =>
                                            editForm.setData(
                                                'enum_values',
                                                event.target.value
                                                    .split(',')
                                                    .map((item) => item.trim())
                                                    .filter((item) => item.length > 0),
                                            )
                                        }
                                        className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                                    />
                                </label>
                            )}
                        </section>

                        <hr className="border-line" />

                        {/* Section 2: On {resource} */}
                        <section className="space-y-3.5">
                            <h3 className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">
                                On {resourceTitle}
                            </h3>

                            <div className="divide-y divide-line rounded-[10px] border border-line bg-surface-subtle text-[13px]">
                                {(
                                    [
                                        ['required', 'Required', 'Record writes must include a value'],
                                        ['sortable', 'Sortable', 'Allow ordering queries by this field'],
                                        ['searchable', 'Searchable', 'Include in full-text record searches'],
                                        ['unique', 'Unique', 'Enforce uniqueness across live records'],
                                    ] as const
                                ).map(([key, label, hint]) => {
                                    const locked = editSensitive && key !== 'required';
                                    return (
                                        <label
                                            key={key}
                                            className="flex items-center justify-between gap-3 px-3.5 py-2.5"
                                        >
                                            <span>
                                                <span className="block font-medium text-foreground">{label}</span>
                                                <span className="text-[12px] text-muted">
                                                    {locked ? 'Not available on a sensitive field' : hint}
                                                </span>
                                            </span>
                                            <input
                                                type="checkbox"
                                                checked={locked ? false : editForm.data[key]}
                                                disabled={locked}
                                                onChange={(event) => editForm.setData(key, event.target.checked)}
                                                className="size-4 accent-foreground disabled:opacity-50"
                                            />
                                        </label>
                                    );
                                })}
                            </div>

                            {/* Clean default control */}
                            <label className="block space-y-1.5 text-[13px]">
                                <span className="font-medium text-soft">Default value</span>
                                {editing.fieldType === 'enum' && editForm.data.enum_values.length > 0 ? (
                                    <select
                                        value={editForm.data.default_value}
                                        onChange={(event) => editForm.setData('default_value', event.target.value)}
                                        className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                                    >
                                        <option value="">No default</option>
                                        {editForm.data.enum_values.map((option) => (
                                            <option key={option} value={option}>
                                                {option}
                                            </option>
                                        ))}
                                    </select>
                                ) : editing.fieldType === 'boolean' ? (
                                    <select
                                        value={editForm.data.default_value}
                                        onChange={(event) => editForm.setData('default_value', event.target.value)}
                                        className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                                    >
                                        <option value="">No default</option>
                                        <option value="true">true</option>
                                        <option value="false">false</option>
                                    </select>
                                ) : (
                                    <input
                                        type="text"
                                        value={editForm.data.default_value}
                                        onChange={(event) => editForm.setData('default_value', event.target.value)}
                                        placeholder="Optional default value"
                                        className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                                    />
                                )}
                                {editForm.errors.default_value && (
                                    <span className="block text-[12px] text-danger">
                                        {editForm.errors.default_value}
                                    </span>
                                )}
                            </label>

                            {/* Editor layout: section + position */}
                            <div className="space-y-1.5">
                                <div className="grid grid-cols-[minmax(0,1fr)_96px] gap-3">
                                    <label className="block space-y-1.5 text-[13px]">
                                        <span className="font-medium text-soft">Section</span>
                                        <input
                                            type="text"
                                            list="resource-sections"
                                            maxLength={64}
                                            value={editForm.data.section}
                                            onChange={(event) => editForm.setData('section', event.target.value)}
                                            placeholder="e.g. Details, Triage"
                                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13px] text-foreground"
                                        />
                                        {editForm.errors.section && (
                                            <span className="block text-[12px] text-danger">
                                                {editForm.errors.section}
                                            </span>
                                        )}
                                    </label>
                                    <label className="block space-y-1.5 text-[13px]">
                                        <span className="font-medium text-soft">Position</span>
                                        <input
                                            type="number"
                                            min={0}
                                            value={editForm.data.position}
                                            onChange={(event) => editForm.setData('position', event.target.value)}
                                            placeholder="Auto"
                                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                                        />
                                        {editForm.errors.position && (
                                            <span className="block text-[12px] text-danger">
                                                {editForm.errors.position}
                                            </span>
                                        )}
                                    </label>
                                </div>
                                <p className="text-[11.5px] text-faint">
                                    Groups and orders this field inside the Record Editor.
                                </p>
                            </div>

                            {/* Collapsible Advanced validation JSON */}
                            <div className="rounded-[10px] border border-line bg-surface-subtle">
                                <button
                                    type="button"
                                    onClick={() => setShowAdvancedJson((prev) => !prev)}
                                    className="flex w-full items-center justify-between px-3.5 py-2.5 text-left text-[12.5px] font-medium text-soft hover:text-foreground"
                                >
                                    <span>Advanced validation JSON</span>
                                    <span className="font-mono text-[11px] text-faint">
                                        {showAdvancedJson ? 'Hide' : 'Show'}
                                    </span>
                                </button>
                                {showAdvancedJson && (
                                    <div className="border-t border-line p-3">
                                        <textarea
                                            rows={5}
                                            value={editForm.data.validations_json}
                                            onChange={(event) =>
                                                editForm.setData('validations_json', event.target.value)
                                            }
                                            placeholder='{ "min_length": 3, "max_length": 160 }'
                                            className="focus-ring w-full rounded-[8px] border border-line-strong bg-code-bg p-2.5 font-mono text-[12px] text-foreground"
                                        />
                                        {editForm.errors.validations_json && (
                                            <span className="mt-1 block text-[12px] text-danger">
                                                {editForm.errors.validations_json}
                                            </span>
                                        )}
                                    </div>
                                )}
                            </div>
                        </section>
                    </form>
                )}
            </SlideOverDrawer>

            {/* Attach Field Drawer */}
            <SlideOverDrawer
                open={attachOpen}
                onClose={() => setAttachOpen(false)}
                title={`Attach field to ${resourceTitle}`}
                subtitle="Pick a reusable field and configure its rules on this resource."
                footer={
                    <>
                        <Link href="/console/fields" className="text-[12.5px] text-muted hover:text-foreground">
                            Manage fields
                        </Link>
                        <div className="flex items-center gap-2">
                            <ConsoleButton variant="secondary" size="sm" onClick={() => setAttachOpen(false)}>
                                Cancel
                            </ConsoleButton>
                            <ConsoleButton
                                variant="primary"
                                size="sm"
                                type="submit"
                                form="attach-field-form"
                                processing={attachForm.processing}
                            >
                                Attach field
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="attach-field-form" onSubmit={submitAttach} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Field</span>
                        <select
                            value={attachForm.data.field_name}
                            onChange={(event) => {
                                const fieldName = event.target.value;
                                const next = availableFields.find((field) => field.name === fieldName);
                                attachForm.setData({
                                    ...attachForm.data,
                                    field_name: fieldName,
                                    sortable: next?.sensitive ? false : attachForm.data.sortable,
                                    searchable: next?.sensitive ? false : attachForm.data.searchable,
                                    unique: next?.sensitive ? false : attachForm.data.unique,
                                });
                            }}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                        >
                            {availableFields.map((field) => (
                                <option key={field.id} value={field.name}>
                                    {field.name} ({field.fieldType}
                                    {field.sensitive ? ', sensitive' : ''})
                                </option>
                            ))}
                        </select>
                        {attachSensitive && (
                            <p className="text-[12px] text-muted">
                                Sensitive fields cannot be unique, searchable, or sortable.
                            </p>
                        )}
                        {attachForm.errors.field_name && (
                            <span className="block text-[12px] text-danger">{attachForm.errors.field_name}</span>
                        )}
                    </label>

                    <div className="divide-y divide-line rounded-[10px] border border-line bg-surface-subtle text-[13px]">
                        {(
                            [
                                ['required', 'Required'],
                                ['sortable', 'Sortable'],
                                ['searchable', 'Searchable'],
                                ['unique', 'Unique'],
                            ] as const
                        ).map(([key, label]) => {
                            const locked = attachSensitive && key !== 'required';
                            return (
                                <label key={key} className="flex items-center justify-between px-3.5 py-2.5">
                                    <span className="font-medium text-foreground">{label}</span>
                                    <input
                                        type="checkbox"
                                        checked={locked ? false : attachForm.data[key]}
                                        disabled={locked}
                                        onChange={(event) => attachForm.setData(key, event.target.checked)}
                                        className="size-4 accent-foreground disabled:opacity-50"
                                    />
                                </label>
                            );
                        })}
                    </div>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Default value</span>
                        {selectedAttachField?.fieldType === 'enum' && selectedAttachField.enumValues ? (
                            <select
                                value={attachForm.data.default_value}
                                onChange={(event) => attachForm.setData('default_value', event.target.value)}
                                className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                            >
                                <option value="">No default</option>
                                {selectedAttachField.enumValues.map((option) => (
                                    <option key={option} value={option}>
                                        {option}
                                    </option>
                                ))}
                            </select>
                        ) : (
                            <input
                                type="text"
                                value={attachForm.data.default_value}
                                onChange={(event) => attachForm.setData('default_value', event.target.value)}
                                placeholder="Optional default"
                                className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                            />
                        )}
                    </label>

                    <div className="space-y-1.5">
                        <div className="grid grid-cols-[minmax(0,1fr)_96px] gap-3">
                            <label className="block space-y-1.5 text-[13px]">
                                <span className="font-medium text-soft">Section</span>
                                <input
                                    type="text"
                                    list="resource-sections"
                                    maxLength={64}
                                    value={attachForm.data.section}
                                    onChange={(event) => attachForm.setData('section', event.target.value)}
                                    placeholder="e.g. Details, Triage"
                                    className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13px] text-foreground"
                                />
                                {attachForm.errors.section && (
                                    <span className="block text-[12px] text-danger">{attachForm.errors.section}</span>
                                )}
                            </label>
                            <label className="block space-y-1.5 text-[13px]">
                                <span className="font-medium text-soft">Position</span>
                                <input
                                    type="number"
                                    min={0}
                                    value={attachForm.data.position}
                                    onChange={(event) => attachForm.setData('position', event.target.value)}
                                    placeholder="Auto"
                                    className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                                />
                                {attachForm.errors.position && (
                                    <span className="block text-[12px] text-danger">{attachForm.errors.position}</span>
                                )}
                            </label>
                        </div>
                        <p className="text-[11.5px] text-faint">
                            Groups and orders this field inside the Record Editor.
                        </p>
                    </div>
                </form>
                <datalist id="resource-sections">
                    {existingSections.map((section) => (
                        <option key={section} value={section} />
                    ))}
                </datalist>
            </SlideOverDrawer>

            {/* New Resource Drawer */}
            <SlideOverDrawer
                open={newResourceOpen}
                onClose={() => setNewResourceOpen(false)}
                title="New resource"
                subtitle="Creates a resource and prepares its backing table."
                footer={
                    <>
                        <span />
                        <div className="flex items-center gap-2">
                            <ConsoleButton variant="secondary" size="sm" onClick={() => setNewResourceOpen(false)}>
                                Cancel
                            </ConsoleButton>
                            <ConsoleButton
                                variant="primary"
                                size="sm"
                                type="submit"
                                form="create-resource-drawer-form"
                                processing={newResourceForm.processing}
                            >
                                Create resource
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="create-resource-drawer-form" onSubmit={submitNewResource} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Name</span>
                        <input
                            type="text"
                            required
                            value={newResourceForm.data.name}
                            onChange={(event) => newResourceForm.setData('name', event.target.value)}
                            placeholder="articles"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13.5px] text-foreground"
                        />
                        {newResourceForm.errors.name && (
                            <span className="block text-[12px] text-danger">{newResourceForm.errors.name}</span>
                        )}
                    </label>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Description</span>
                        <textarea
                            rows={3}
                            value={newResourceForm.data.description}
                            onChange={(event) => newResourceForm.setData('description', event.target.value)}
                            className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3 py-2 text-[13.5px] text-foreground"
                        />
                    </label>

                    <div className="divide-y divide-line rounded-[10px] border border-line bg-surface-subtle text-[13px]">
                        <label className="flex items-center justify-between px-3.5 py-2.5">
                            <span className="font-medium text-foreground">Enabled</span>
                            <input
                                type="checkbox"
                                checked={newResourceForm.data.enabled}
                                onChange={(event) => newResourceForm.setData('enabled', event.target.checked)}
                                className="size-4 accent-foreground"
                            />
                        </label>
                        <label className="flex items-center justify-between px-3.5 py-2.5">
                            <span className="font-medium text-foreground">Read-only</span>
                            <input
                                type="checkbox"
                                checked={newResourceForm.data.read_only}
                                onChange={(event) => newResourceForm.setData('read_only', event.target.checked)}
                                className="size-4 accent-foreground"
                            />
                        </label>
                        <label className="flex items-center justify-between px-3.5 py-2.5">
                            <span className="font-medium text-foreground">Allow anonymous access</span>
                            <input
                                type="checkbox"
                                checked={newResourceForm.data.allow_anonymous_access}
                                onChange={(event) =>
                                    newResourceForm.setData('allow_anonymous_access', event.target.checked)
                                }
                                className="size-4 accent-foreground"
                            />
                        </label>
                    </div>
                </form>
            </SlideOverDrawer>

            <ConfirmDialog
                open={Boolean(detachTarget)}
                onClose={() => setDetachTarget(null)}
                onConfirm={confirmDetach}
                title={`Detach field from ${resource.name}?`}
                targetLabel={detachTarget ? `${resource.name}.${detachTarget.name}` : ''}
                description="Detaching removes this field from the resource schema while keeping the shared field definition."
                confirmLabel={`Detach from ${resource.name}`}
                processing={detaching}
            />
        </ConsoleLayout>
    );
}
