import { router, useForm } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { FilterInput } from '../../../components/console/FilterInput';
import { PageHeader } from '../../../components/console/PageHeader';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { PlusIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { FieldDto } from '../../../types/console';

interface Props {
    fields: FieldDto[];
    contentTypes: string[];
    relationTypes: string[];
    onDeleteOptions: string[];
    relationTargets: string[];
}

export default function FieldsIndex({ fields, contentTypes, relationTypes, onDeleteOptions, relationTargets }: Props) {
    const [search, setSearch] = useState('');
    const [typeFilter, setTypeFilter] = useState<string>('all');
    const [drawerOpen, setDrawerOpen] = useState(false);
    const [editing, setEditing] = useState<FieldDto | null>(null);
    const [deleteTarget, setDeleteTarget] = useState<FieldDto | null>(null);
    const [deleting, setDeleting] = useState(false);

    const form = useForm({
        name: '',
        field_type: 'string',
        display_name: '',
        description: '',
        enum_values: [] as string[],
        relation_resource: relationTargets[0] ?? '',
        relation_type: relationTypes[0] ?? 'many-to-one',
        relation_on_delete: 'restrict',
        sensitive: false,
    });

    const filtered = useMemo(() => {
        const query = search.trim().toLowerCase();
        return fields.filter((field) => {
            if (typeFilter !== 'all' && field.fieldType !== typeFilter) {
                return false;
            }
            if (!query) {
                return true;
            }
            return (
                field.name.toLowerCase().includes(query) ||
                field.fieldType.toLowerCase().includes(query) ||
                (field.displayName && field.displayName.toLowerCase().includes(query))
            );
        });
    }, [fields, search, typeFilter]);

    const openCreate = () => {
        setEditing(null);
        form.setData({
            name: '',
            field_type: 'string',
            display_name: '',
            description: '',
            enum_values: [],
            relation_resource: relationTargets[0] ?? '',
            relation_type: relationTypes[0] ?? 'many-to-one',
            relation_on_delete: 'restrict',
            sensitive: false,
        });
        form.clearErrors();
        setDrawerOpen(true);
    };

    const openEdit = (field: FieldDto) => {
        setEditing(field);
        const rel = field.relations as { resource?: string; type?: string; onDelete?: string } | null;
        form.setData({
            name: field.name,
            field_type: field.fieldType,
            display_name: field.displayName ?? '',
            description: field.description ?? '',
            enum_values: field.enumValues ?? [],
            relation_resource: rel?.resource ?? relationTargets[0] ?? '',
            relation_type: rel?.type ?? relationTypes[0] ?? 'many-to-one',
            relation_on_delete: rel?.onDelete ?? 'restrict',
            sensitive: field.fieldType === 'relation' ? false : field.sensitive,
        });
        form.clearErrors();
        setDrawerOpen(true);
    };

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        if (editing) {
            form.patch(`/console/fields/${editing.id}`, {
                preserveScroll: true,
                onSuccess: () => setDrawerOpen(false),
            });
        } else {
            form.post('/console/fields', {
                preserveScroll: true,
                onSuccess: () => setDrawerOpen(false),
            });
        }
    };

    const confirmDelete = () => {
        if (!deleteTarget) {
            return;
        }
        setDeleting(true);
        router.delete(`/console/fields/${deleteTarget.id}`, {
            preserveScroll: true,
            onFinish: () => {
                setDeleting(false);
                setDeleteTarget(null);
                setDrawerOpen(false);
            },
        });
    };

    return (
        <ConsoleLayout
            title="Fields"
            breadcrumbs={[{ label: 'Content & Schema' }, { label: 'Fields' }]}
            topBarActions={
                <ConsoleButton variant="primary" size="sm" onClick={openCreate}>
                    <PlusIcon className="size-3.5" />
                    New field
                </ConsoleButton>
            }
        >
            <PageHeader
                title="Fields"
                subtitle="Reusable field definitions that can be attached across multiple resources with per-resource bindings."
            />

            <div className="mt-5 flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-1.5">
                    {['all', ...contentTypes].map((type) => (
                        <button
                            key={type}
                            type="button"
                            onClick={() => setTypeFilter(type)}
                            className={`focus-ring rounded-full border px-2.5 py-1 text-[12px] font-medium transition-colors ${
                                typeFilter === type
                                    ? 'border-foreground bg-foreground text-ink'
                                    : 'border-line bg-surface text-muted hover:border-line-strong hover:text-foreground'
                            }`}
                        >
                            {type === 'all' ? 'All types' : type}
                        </button>
                    ))}
                </div>

                <FilterInput
                    value={search}
                    onChange={setSearch}
                    placeholder="Filter fields..."
                    className="w-full sm:w-64"
                />
            </div>

            <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                {filtered.length === 0 ? (
                    <div className="px-6 py-14 text-center">
                        <p className="text-[14px] font-medium text-foreground">No fields found</p>
                        <p className="mt-1 text-[13px] text-muted">
                            Create reusable fields here, then attach them to any resource schema.
                        </p>
                    </div>
                ) : (
                    <table className="w-full border-collapse text-left text-[13.5px]">
                        <thead>
                            <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                <th className="py-2.5 pl-4 pr-3 font-medium">Field</th>
                                <th className="py-2.5 pr-3 font-medium">Type</th>
                                <th className="py-2.5 pr-3 font-medium">Details</th>
                                <th className="py-2.5 pr-4 text-right font-medium">Used by</th>
                            </tr>
                        </thead>
                        <tbody>
                            {filtered.map((field) => {
                                const rel = field.relations as { resource?: string; type?: string } | null;
                                return (
                                    <tr
                                        key={field.id}
                                        onClick={() => openEdit(field)}
                                        className="cursor-pointer border-b border-line last:border-b-0 transition-colors hover:bg-surface-subtle/70"
                                    >
                                        <td className="py-3 pl-4 pr-3">
                                            <div className="flex items-center gap-2">
                                                <span className="font-mono text-[13px] font-medium text-foreground">
                                                    {field.name}
                                                </span>
                                                {field.displayName && (
                                                    <span className="text-[12.5px] text-muted">
                                                        {field.displayName}
                                                    </span>
                                                )}
                                                {field.sensitive && (
                                                    <span className="rounded-[6px] border border-line bg-surface-subtle px-1.5 py-0.5 text-[11px] text-muted">
                                                        sensitive
                                                    </span>
                                                )}
                                            </div>
                                            {field.description && (
                                                <p className="mt-0.5 line-clamp-1 text-[12px] text-faint">
                                                    {field.description}
                                                </p>
                                            )}
                                        </td>
                                        <td className="py-3 pr-3 whitespace-nowrap">
                                            <span className="rounded-[6px] border border-line bg-surface-subtle px-2 py-0.5 font-mono text-[11.5px] text-soft">
                                                {field.fieldType}
                                            </span>
                                        </td>
                                        <td className="py-3 pr-3 font-mono text-[12px] text-muted">
                                            {field.fieldType === 'enum' && field.enumValues
                                                ? field.enumValues.join(' · ')
                                                : field.fieldType === 'relation' && rel?.resource
                                                  ? `${rel.type ?? 'relation'} → ${rel.resource}`
                                                  : '—'}
                                        </td>
                                        <td className="py-3 pr-4 text-right font-mono text-[12px] text-faint">
                                            {field.usedBy.length === 0 ? 'Unused' : field.usedBy.join(', ')}
                                        </td>
                                    </tr>
                                );
                            })}
                        </tbody>
                    </table>
                )}
            </div>

            <SlideOverDrawer
                open={drawerOpen}
                onClose={() => setDrawerOpen(false)}
                title={editing ? editing.name : 'New field'}
                monoTitle={Boolean(editing)}
                subtitle={
                    editing
                        ? `Used by ${editing.usedBy.length} ${editing.usedBy.length === 1 ? 'resource' : 'resources'}`
                        : 'Create a reusable field that can be attached to resources.'
                }
                footer={
                    <>
                        {editing ? (
                            <ConsoleButton variant="danger" size="sm" onClick={() => setDeleteTarget(editing)}>
                                Soft Delete
                            </ConsoleButton>
                        ) : (
                            <span />
                        )}
                        <div className="flex items-center gap-2">
                            <ConsoleButton variant="secondary" size="sm" onClick={() => setDrawerOpen(false)}>
                                Cancel
                            </ConsoleButton>
                            <ConsoleButton
                                variant="primary"
                                size="sm"
                                type="submit"
                                form="field-form"
                                processing={form.processing}
                            >
                                {editing ? 'Save field' : 'Create field'}
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="field-form" onSubmit={submit} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Name</span>
                        <input
                            type="text"
                            required
                            value={form.data.name}
                            onChange={(event) => form.setData('name', event.target.value)}
                            placeholder="published_at"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                        />
                        {form.errors.name && <span className="block text-[12px] text-danger">{form.errors.name}</span>}
                    </label>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Field type</span>
                        <select
                            value={form.data.field_type}
                            onChange={(event) => {
                                const fieldType = event.target.value;
                                form.setData({
                                    ...form.data,
                                    field_type: fieldType,
                                    sensitive: fieldType === 'relation' ? false : form.data.sensitive,
                                });
                            }}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                        >
                            {contentTypes.map((type) => (
                                <option key={type} value={type}>
                                    {type}
                                </option>
                            ))}
                        </select>
                    </label>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Display name</span>
                        <input
                            type="text"
                            value={form.data.display_name}
                            onChange={(event) => form.setData('display_name', event.target.value)}
                            placeholder="Published at"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                        />
                    </label>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Description</span>
                        <textarea
                            rows={2}
                            value={form.data.description}
                            onChange={(event) => form.setData('description', event.target.value)}
                            className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3 py-2 text-[13.5px] text-foreground"
                        />
                    </label>

                    {form.data.field_type === 'enum' && (
                        <label className="block space-y-1.5 text-[13px]">
                            <span className="font-medium text-soft">Allowed values (comma-separated)</span>
                            <input
                                type="text"
                                required
                                value={form.data.enum_values.join(', ')}
                                onChange={(event) =>
                                    form.setData(
                                        'enum_values',
                                        event.target.value
                                            .split(',')
                                            .map((item) => item.trim())
                                            .filter((item) => item.length > 0),
                                    )
                                }
                                placeholder="draft, review, published, archived"
                                className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                            />
                        </label>
                    )}

                    {form.data.field_type !== 'relation' && (
                        <label className="flex items-center justify-between gap-3 rounded-[10px] border border-line bg-surface-subtle px-3.5 py-2.5 text-[13px]">
                            <span>
                                <span className="block font-medium text-foreground">Sensitive</span>
                                <span className="text-[12px] text-muted">
                                    Encrypt at rest and mask the value on reads
                                </span>
                            </span>
                            <input
                                type="checkbox"
                                checked={form.data.sensitive}
                                onChange={(event) => form.setData('sensitive', event.target.checked)}
                                className="size-4 accent-foreground"
                            />
                        </label>
                    )}

                    {form.data.field_type === 'relation' && (
                        <div className="space-y-3 rounded-[10px] border border-line bg-surface-subtle p-3.5">
                            <p className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">
                                Relation target
                            </p>
                            <label className="block space-y-1 text-[13px]">
                                <span className="font-medium text-soft">Target resource</span>
                                <select
                                    value={form.data.relation_resource}
                                    onChange={(event) => form.setData('relation_resource', event.target.value)}
                                    className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                                >
                                    {relationTargets.map((target) => (
                                        <option key={target} value={target}>
                                            {target}
                                        </option>
                                    ))}
                                </select>
                            </label>
                            <div className="grid grid-cols-2 gap-3">
                                <label className="block space-y-1 text-[13px]">
                                    <span className="font-medium text-soft">Cardinality</span>
                                    <select
                                        value={form.data.relation_type}
                                        onChange={(event) => form.setData('relation_type', event.target.value)}
                                        className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-2.5 font-mono text-[12.5px] text-foreground"
                                    >
                                        {relationTypes.map((type) => (
                                            <option key={type} value={type}>
                                                {type}
                                            </option>
                                        ))}
                                    </select>
                                </label>
                                <label className="block space-y-1 text-[13px]">
                                    <span className="font-medium text-soft">On delete</span>
                                    <select
                                        value={form.data.relation_on_delete}
                                        onChange={(event) => form.setData('relation_on_delete', event.target.value)}
                                        className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-2.5 font-mono text-[12.5px] text-foreground"
                                    >
                                        {onDeleteOptions.map((opt) => (
                                            <option key={opt} value={opt}>
                                                {opt}
                                            </option>
                                        ))}
                                    </select>
                                </label>
                            </div>
                        </div>
                    )}
                </form>
            </SlideOverDrawer>

            <ConfirmDialog
                open={Boolean(deleteTarget)}
                onClose={() => setDeleteTarget(null)}
                onConfirm={confirmDelete}
                title="Soft Delete field?"
                targetLabel={deleteTarget?.name ?? ''}
                description="This field will be detached from every resource and soft-deleted."
                confirmLabel="Soft Delete"
                processing={deleting}
            />
        </ConsoleLayout>
    );
}
