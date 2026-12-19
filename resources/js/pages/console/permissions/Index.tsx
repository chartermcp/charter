import { router, useForm } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { PageHeader } from '../../../components/console/PageHeader';
import { formatResourceName } from '../../../components/console/format';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { StatusPill } from '../../../components/console/StatusPill';
import { PlusIcon, XIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { PermissionRuleDto, RoleDto } from '../../../types/console';

interface MatrixResource {
    id: string;
    name: string;
    enabled: boolean;
    readOnly: boolean;
    allowAnonymousAccess: boolean;
    fields: string[];
}

type ActionKind = 'create' | 'read' | 'update' | 'delete';
const ACTIONS: ActionKind[] = ['create', 'read', 'update', 'delete'];

interface Props {
    roles: RoleDto[];
    resources: MatrixResource[];
    permissions: PermissionRuleDto[];
    selectedRole: string | null;
}

interface FilterSentence {
    field: string;
    operator: string;
    mode: 'literal' | 'claim';
    value: string;
}

interface CheckSentence {
    field: string;
    mode: 'literal' | 'claim';
    value: string;
}

function parseFilterSentences(raw: unknown): FilterSentence[] {
    if (!Array.isArray(raw)) {
        return [];
    }
    return raw
        .filter((item): item is Record<string, unknown> => typeof item === 'object' && item !== null)
        .map((item) => {
            const field = typeof item.field === 'string' ? item.field : '';
            const operator = typeof item.operator === 'string' ? item.operator : 'eq';
            if (typeof item.claim === 'string') {
                return { field, operator, mode: 'claim' as const, value: item.claim };
            }
            const value =
                item.value === undefined || item.value === null
                    ? ''
                    : typeof item.value === 'string'
                      ? item.value
                      : JSON.stringify(item.value);
            return { field, operator, mode: 'literal' as const, value };
        })
        .filter((row) => row.field.length > 0);
}

function serializeFilterSentences(sentences: FilterSentence[]): string {
    const valid = sentences.filter((row) => row.field.trim().length > 0);
    if (valid.length === 0) {
        return '';
    }
    const objects = valid.map((row) => {
        if (row.operator === 'is_null' || row.operator === 'is_not_null') {
            return { field: row.field, operator: row.operator };
        }
        if (row.mode === 'claim') {
            return { field: row.field, operator: row.operator, claim: row.value || 'id' };
        }
        return { field: row.field, operator: row.operator, value: parseScalar(row.value) };
    });
    return JSON.stringify(objects, null, 2);
}

function parseCheckSentences(raw: unknown): CheckSentence[] {
    if (!Array.isArray(raw)) {
        return [];
    }
    return raw
        .filter((item): item is Record<string, unknown> => typeof item === 'object' && item !== null)
        .map((item) => {
            const field = typeof item.field === 'string' ? item.field : '';
            if (typeof item.claim === 'string') {
                return { field, mode: 'claim' as const, value: item.claim };
            }
            const value =
                item.value === undefined || item.value === null
                    ? ''
                    : typeof item.value === 'string'
                      ? item.value
                      : JSON.stringify(item.value);
            return { field, mode: 'literal' as const, value };
        })
        .filter((row) => row.field.length > 0);
}

function serializeCheckSentences(sentences: CheckSentence[]): string {
    const valid = sentences.filter((row) => row.field.trim().length > 0);
    if (valid.length === 0) {
        return '';
    }
    const objects = valid.map((row) =>
        row.mode === 'claim'
            ? { field: row.field, claim: row.value || 'id' }
            : { field: row.field, value: parseScalar(row.value) },
    );
    return JSON.stringify(objects, null, 2);
}

function parseScalar(raw: string): unknown {
    const trimmed = raw.trim();
    if (trimmed === 'true') return true;
    if (trimmed === 'false') return false;
    if (trimmed !== '' && !Number.isNaN(Number(trimmed))) return Number(trimmed);
    return raw;
}

function describeCell(
    rule: PermissionRuleDto | undefined,
    resource: MatrixResource,
    action: ActionKind,
): { label: string; tone: 'granted' | 'partial' | 'none' | 'unavailable' } {
    if (resource.readOnly && action !== 'read') {
        return { label: 'Not offered', tone: 'unavailable' };
    }
    if (!rule) {
        return { label: 'No access', tone: 'none' };
    }

    const filterCount = Array.isArray(rule.filters) ? rule.filters.length : 0;
    const checkCount = Array.isArray(rule.checks) ? rule.checks.length : 0;
    const constraintCount = filterCount + checkCount;
    const suffix = constraintCount > 0 ? ` · ${constraintCount} ${constraintCount === 1 ? 'filter' : 'filters'}` : '';

    if (action === 'delete') {
        return {
            label: constraintCount > 0 ? `Allowed${suffix}` : 'Allowed',
            tone: constraintCount > 0 ? 'partial' : 'granted',
        };
    }

    const hasAll = rule.fields.includes('*');
    const totalFields = resource.fields.length;

    if (hasAll || (totalFields > 0 && rule.fields.length >= totalFields)) {
        return {
            label: `All fields${suffix}`,
            tone: constraintCount > 0 ? 'partial' : 'granted',
        };
    }

    if (rule.fields.length === 0) {
        return { label: `0 fields${suffix}`, tone: 'partial' };
    }

    return {
        label: `${rule.fields.length} of ${totalFields} fields${suffix}`,
        tone: 'partial',
    };
}

export default function PermissionsIndex({ roles, resources, permissions, selectedRole }: Props) {
    const [activeRoleName, setActiveRoleName] = useState<string>(selectedRole ?? roles[0]?.name ?? '');
    const activeRole = roles.find((role) => role.name === activeRoleName) ?? roles[0] ?? null;

    const [editingCell, setEditingCell] = useState<{
        resource: MatrixResource;
        action: ActionKind;
        existing: PermissionRuleDto | null;
    } | null>(null);
    const [filterRows, setFilterRows] = useState<FilterSentence[]>([]);
    const [checkRows, setCheckRows] = useState<CheckSentence[]>([]);
    const [rawDslMode, setRawDslMode] = useState(false);

    const [newRoleOpen, setNewRoleOpen] = useState(false);
    const [editRoleOpen, setEditRoleOpen] = useState(false);
    const [revokeTarget, setRevokeTarget] = useState<PermissionRuleDto | null>(null);
    const [revoking, setRevoking] = useState(false);
    const [deleteRoleOpen, setDeleteRoleOpen] = useState(false);
    const [deletingRole, setDeletingRole] = useState(false);

    const ruleForm = useForm({
        role_id: '',
        resource_id: '',
        action: 'read' as ActionKind,
        all_fields: true,
        fields: [] as string[],
        filters_json: '',
        checks_json: '',
        description: '',
    });

    const roleForm = useForm({
        name: '',
        description: '',
    });

    const permissionsByCell = useMemo(() => {
        const map = new Map<string, PermissionRuleDto>();
        if (!activeRole) {
            return map;
        }
        for (const permission of permissions) {
            if (permission.roleId === activeRole.id) {
                map.set(`${permission.resourceId}:${permission.action}`, permission);
            }
        }
        return map;
    }, [permissions, activeRole]);

    const openCellDrawer = (resource: MatrixResource, action: ActionKind) => {
        if (!activeRole || (resource.readOnly && action !== 'read')) {
            return;
        }
        const existing = permissionsByCell.get(`${resource.id}:${action}`) ?? null;
        const allFields = existing ? existing.fields.includes('*') : true;
        const selectedFields = existing ? (allFields ? resource.fields : existing.fields) : resource.fields;

        const parsedFilters = parseFilterSentences(existing?.filters);
        const parsedChecks = parseCheckSentences(existing?.checks);
        setFilterRows(parsedFilters);
        setCheckRows(parsedChecks);
        setRawDslMode(false);

        ruleForm.setData({
            role_id: activeRole.id,
            resource_id: resource.id,
            action,
            all_fields: allFields,
            fields: selectedFields,
            filters_json: existing?.filters ? JSON.stringify(existing.filters, null, 2) : '',
            checks_json: existing?.checks ? JSON.stringify(existing.checks, null, 2) : '',
            description: existing?.description ?? '',
        });
        ruleForm.clearErrors();
        setEditingCell({ resource, action, existing });
    };

    const toggleFieldChip = (fieldName: string) => {
        if (!editingCell) {
            return;
        }
        const current = ruleForm.data.all_fields ? editingCell.resource.fields : ruleForm.data.fields;
        const exists = current.includes(fieldName);
        const next = exists ? current.filter((item) => item !== fieldName) : [...current, fieldName];
        ruleForm.setData({
            ...ruleForm.data,
            all_fields: false,
            fields: next,
        });
    };

    const syncFiltersFromSentences = (nextRows: FilterSentence[]) => {
        setFilterRows(nextRows);
        ruleForm.setData('filters_json', serializeFilterSentences(nextRows));
    };

    const syncChecksFromSentences = (nextRows: CheckSentence[]) => {
        setCheckRows(nextRows);
        ruleForm.setData('checks_json', serializeCheckSentences(nextRows));
    };

    const submitRule = (event: React.FormEvent) => {
        event.preventDefault();
        if (!editingCell) {
            return;
        }
        if (editingCell.existing) {
            ruleForm.patch(`/console/permissions/${editingCell.existing.id}`, {
                preserveScroll: true,
                onSuccess: () => setEditingCell(null),
            });
        } else {
            ruleForm.post('/console/permissions', {
                preserveScroll: true,
                onSuccess: () => setEditingCell(null),
            });
        }
    };

    const confirmRevoke = () => {
        if (!revokeTarget) {
            return;
        }
        setRevoking(true);
        router.delete(`/console/permissions/${revokeTarget.id}`, {
            preserveScroll: true,
            onFinish: () => {
                setRevoking(false);
                setRevokeTarget(null);
                setEditingCell(null);
            },
        });
    };

    const openCreateRole = () => {
        roleForm.setData({ name: '', description: '' });
        roleForm.clearErrors();
        setNewRoleOpen(true);
    };

    const openEditRole = () => {
        if (!activeRole) {
            return;
        }
        roleForm.setData({ name: activeRole.name, description: activeRole.description ?? '' });
        roleForm.clearErrors();
        setEditRoleOpen(true);
    };

    const submitCreateRole = (event: React.FormEvent) => {
        event.preventDefault();
        roleForm.post('/console/roles', {
            onSuccess: () => {
                setActiveRoleName(roleForm.data.name.trim().toLowerCase());
                setNewRoleOpen(false);
            },
        });
    };

    const submitEditRole = (event: React.FormEvent) => {
        event.preventDefault();
        if (!activeRole) {
            return;
        }
        roleForm.patch(`/console/roles/${activeRole.id}`, {
            onSuccess: () => {
                setActiveRoleName(roleForm.data.name.trim().toLowerCase());
                setEditRoleOpen(false);
            },
        });
    };

    const confirmDeleteRole = () => {
        if (!activeRole) {
            return;
        }
        setDeletingRole(true);
        router.delete(`/console/roles/${activeRole.id}`, {
            onFinish: () => {
                setDeletingRole(false);
                setDeleteRoleOpen(false);
                setEditRoleOpen(false);
            },
        });
    };

    return (
        <ConsoleLayout
            title="Roles & Permissions"
            breadcrumbs={[{ label: 'Access Control' }, { label: 'Roles & Permissions' }]}
            topBarActions={
                <>
                    {activeRole && (
                        <ConsoleButton variant="secondary" size="sm" onClick={openEditRole}>
                            Edit role
                        </ConsoleButton>
                    )}
                    <ConsoleButton variant="primary" size="sm" onClick={openCreateRole}>
                        <PlusIcon className="size-3.5" />
                        New role
                    </ConsoleButton>
                </>
            }
        >
            <PageHeader
                title="Roles & Permissions"
                subtitle="Control which fields each role can create, read, update, or delete — with row filters and write checks."
            />

            {/* Role switcher tabs */}
            <div className="mt-5 flex flex-wrap items-center justify-between gap-3">
                <SegmentedControl className="flex-wrap">
                    {roles.map((role) => (
                        <SegmentedTab
                            key={role.id}
                            label={role.name}
                            count={
                                role.isAnonymous
                                    ? 'anonymous'
                                    : `${role.userCount} ${role.userCount === 1 ? 'user' : 'users'}`
                            }
                            active={activeRole?.id === role.id}
                            onClick={() => setActiveRoleName(role.name)}
                        />
                    ))}
                </SegmentedControl>
            </div>

            {/* Plain-English multi-role merge note */}
            <div className="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-[11px] border border-line bg-surface-subtle px-4 py-2.5 text-[12.5px] text-muted">
                <span>
                    When a user holds multiple roles, Charter unions their field grants and combines row filters with{' '}
                    <span className="font-mono text-foreground">OR</span>. Click any cell below to grant or edit access.
                </span>
                <div className="flex items-center gap-3 text-[11.5px]">
                    <span className="inline-flex items-center gap-1.5">
                        <span className="size-2 rounded-full bg-success" />
                        Full access
                    </span>
                    <span className="inline-flex items-center gap-1.5">
                        <span className="size-2 rounded-full bg-warning" />
                        Scoped / filtered
                    </span>
                    <span className="inline-flex items-center gap-1.5">
                        <span className="size-2 rounded-full bg-line-strong" />
                        No access
                    </span>
                </div>
            </div>

            {/* Plain-language matrix */}
            <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                {resources.length === 0 ? (
                    <div className="px-6 py-14 text-center text-[13.5px] text-muted">
                        Create a resource first to configure role permissions.
                    </div>
                ) : (
                    <div className="overflow-x-auto">
                        <table className="w-full border-collapse text-left text-[13.5px]">
                            <thead>
                                <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                    <th className="py-2.5 pl-4 pr-3 font-medium">Resource</th>
                                    <th className="py-2.5 px-3 font-medium">Create</th>
                                    <th className="py-2.5 px-3 font-medium">Read</th>
                                    <th className="py-2.5 px-3 font-medium">Update</th>
                                    <th className="py-2.5 pl-3 pr-4 font-medium">Delete</th>
                                </tr>
                            </thead>
                            <tbody>
                                {resources.map((resource) => (
                                    <tr key={resource.id} className="border-b border-line last:border-b-0">
                                        <td className="py-3 pl-4 pr-3 whitespace-nowrap">
                                            <div className="flex items-center gap-2">
                                                <span className="text-[13px] font-medium text-foreground">
                                                    {formatResourceName(resource.name)}
                                                </span>
                                                {resource.readOnly && <StatusPill label="Read-only" tone="readonly" />}
                                            </div>
                                        </td>

                                        {ACTIONS.map((action) => {
                                            const rule = permissionsByCell.get(`${resource.id}:${action}`);
                                            const cell = describeCell(rule, resource, action);
                                            const pillClasses =
                                                cell.tone === 'granted'
                                                    ? 'border-success/25 bg-success/10 text-success hover:border-success/50'
                                                    : cell.tone === 'partial'
                                                      ? 'border-warning/30 bg-warning/10 text-warning hover:border-warning/60'
                                                      : cell.tone === 'unavailable'
                                                        ? 'border-transparent bg-transparent text-faint cursor-not-allowed'
                                                        : 'border-line bg-surface-subtle text-muted hover:border-line-strong hover:text-foreground';

                                            return (
                                                <td key={action} className="py-2.5 px-3 whitespace-nowrap">
                                                    <button
                                                        type="button"
                                                        disabled={cell.tone === 'unavailable' || !activeRole}
                                                        onClick={() => openCellDrawer(resource, action)}
                                                        className={`focus-ring inline-flex items-center rounded-full border px-3 py-1 text-[12px] font-medium transition-colors ${pillClasses}`}
                                                    >
                                                        {cell.label}
                                                    </button>
                                                </td>
                                            );
                                        })}
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}
            </div>

            {/* Rule SlideOverDrawer */}
            <SlideOverDrawer
                open={Boolean(editingCell)}
                onClose={() => setEditingCell(null)}
                title={
                    editingCell
                        ? `${activeRole?.name} · ${editingCell.action} ${formatResourceName(editingCell.resource.name)}`
                        : ''
                }
                monoTitle
                subtitle={
                    editingCell?.existing
                        ? 'Edit allowed fields, row filters, and write checks for this rule.'
                        : 'Grant this role access to the selected action.'
                }
                footer={
                    editingCell && (
                        <>
                            {editingCell.existing ? (
                                <ConsoleButton
                                    variant="danger"
                                    size="sm"
                                    onClick={() => setRevokeTarget(editingCell.existing)}
                                >
                                    Revoke access
                                </ConsoleButton>
                            ) : (
                                <span />
                            )}
                            <div className="flex items-center gap-2">
                                <ConsoleButton variant="secondary" size="sm" onClick={() => setEditingCell(null)}>
                                    Cancel
                                </ConsoleButton>
                                <ConsoleButton
                                    variant="primary"
                                    size="sm"
                                    type="submit"
                                    form="permission-rule-form"
                                    processing={ruleForm.processing}
                                >
                                    {editingCell.existing ? 'Save rule' : 'Grant access'}
                                </ConsoleButton>
                            </div>
                        </>
                    )
                }
            >
                {editingCell && (
                    <form id="permission-rule-form" onSubmit={submitRule} className="space-y-6">
                        {/* Fields section */}
                        {editingCell.action !== 'delete' && (
                            <section className="space-y-3">
                                <div className="flex items-center justify-between">
                                    <h3 className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">
                                        {editingCell.action === 'read' ? 'Readable fields' : 'Writable fields'}
                                    </h3>
                                    <label className="inline-flex items-center gap-2 text-[12.5px] font-medium text-foreground">
                                        <input
                                            type="checkbox"
                                            checked={ruleForm.data.all_fields}
                                            onChange={(event) => {
                                                const checked = event.target.checked;
                                                ruleForm.setData({
                                                    ...ruleForm.data,
                                                    all_fields: checked,
                                                    fields: checked
                                                        ? editingCell.resource.fields
                                                        : ruleForm.data.fields,
                                                });
                                            }}
                                            className="size-4 accent-foreground"
                                        />
                                        Select all fields
                                    </label>
                                </div>

                                <div className="flex flex-wrap gap-1.5">
                                    {editingCell.resource.fields.map((fieldName) => {
                                        const active =
                                            ruleForm.data.all_fields || ruleForm.data.fields.includes(fieldName);
                                        return (
                                            <button
                                                key={fieldName}
                                                type="button"
                                                onClick={() => toggleFieldChip(fieldName)}
                                                className={`focus-ring rounded-[7px] border px-2.5 py-1 font-mono text-[12px] transition-colors ${
                                                    active
                                                        ? 'border-foreground bg-foreground text-ink'
                                                        : 'border-line bg-surface-subtle text-muted hover:border-line-strong hover:text-foreground'
                                                }`}
                                            >
                                                {fieldName}
                                            </button>
                                        );
                                    })}
                                </div>
                                {ruleForm.errors.fields && (
                                    <p className="text-[12px] text-danger">{ruleForm.errors.fields}</p>
                                )}
                            </section>
                        )}

                        <hr className="border-line" />

                        {/* Sentence-first Row Filters */}
                        <section className="space-y-3">
                            <div className="flex items-center justify-between">
                                <h3 className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">
                                    Row filters
                                </h3>
                                <div className="flex items-center gap-3">
                                    <button
                                        type="button"
                                        onClick={() => setRawDslMode((prev) => !prev)}
                                        className="text-[12px] font-medium text-muted hover:text-foreground"
                                    >
                                        {rawDslMode ? 'Visual editor' : 'Edit JSON DSL'}
                                    </button>
                                    {!rawDslMode && (
                                        <button
                                            type="button"
                                            onClick={() =>
                                                syncFiltersFromSentences([
                                                    ...filterRows,
                                                    {
                                                        field: editingCell.resource.fields[0] ?? 'status',
                                                        operator: 'eq',
                                                        mode: 'literal',
                                                        value: '',
                                                    },
                                                ])
                                            }
                                            className="text-[12px] font-medium text-foreground hover:underline"
                                        >
                                            + Add filter
                                        </button>
                                    )}
                                </div>
                            </div>

                            {!rawDslMode ? (
                                <div className="space-y-2.5">
                                    {filterRows.length === 0 ? (
                                        <p className="text-[12.5px] text-muted">
                                            No row filters — applies to every live record in{' '}
                                            <span className="font-mono">{editingCell.resource.name}</span>.
                                        </p>
                                    ) : (
                                        filterRows.map((row, idx) => (
                                            <div
                                                key={idx}
                                                className="space-y-2 rounded-[10px] border border-line bg-surface-subtle p-3"
                                            >
                                                <div className="flex items-center justify-between gap-2 text-[12px] text-muted">
                                                    <span>Only rows where</span>
                                                    <button
                                                        type="button"
                                                        aria-label="Remove filter"
                                                        onClick={() =>
                                                            syncFiltersFromSentences(
                                                                filterRows.filter((_, i) => i !== idx),
                                                            )
                                                        }
                                                        className="rounded p-0.5 text-faint hover:text-danger"
                                                    >
                                                        <XIcon className="size-3.5" />
                                                    </button>
                                                </div>
                                                <div className="grid grid-cols-2 gap-2">
                                                    <select
                                                        value={row.field}
                                                        onChange={(event) =>
                                                            syncFiltersFromSentences(
                                                                filterRows.map((item, i) =>
                                                                    i === idx
                                                                        ? { ...item, field: event.target.value }
                                                                        : item,
                                                                ),
                                                            )
                                                        }
                                                        className="focus-ring h-8 rounded-[7px] border border-line-strong bg-input-bg px-2 font-mono text-[12px] text-foreground"
                                                    >
                                                        {editingCell.resource.fields.map((field) => (
                                                            <option key={field} value={field}>
                                                                {field}
                                                            </option>
                                                        ))}
                                                    </select>
                                                    <select
                                                        value={row.operator}
                                                        onChange={(event) =>
                                                            syncFiltersFromSentences(
                                                                filterRows.map((item, i) =>
                                                                    i === idx
                                                                        ? { ...item, operator: event.target.value }
                                                                        : item,
                                                                ),
                                                            )
                                                        }
                                                        className="focus-ring h-8 rounded-[7px] border border-line-strong bg-input-bg px-2 text-[12px] text-foreground"
                                                    >
                                                        <option value="eq">equals</option>
                                                        <option value="neq">does not equal</option>
                                                        <option value="gt">greater than</option>
                                                        <option value="gte">at least</option>
                                                        <option value="lt">less than</option>
                                                        <option value="lte">at most</option>
                                                        <option value="is_null">is empty</option>
                                                        <option value="is_not_null">is set</option>
                                                    </select>
                                                </div>
                                                {row.operator !== 'is_null' && row.operator !== 'is_not_null' && (
                                                    <div className="grid grid-cols-[120px_1fr] gap-2">
                                                        <select
                                                            value={row.mode}
                                                            onChange={(event) =>
                                                                syncFiltersFromSentences(
                                                                    filterRows.map((item, i) =>
                                                                        i === idx
                                                                            ? {
                                                                                  ...item,
                                                                                  mode: event.target.value as
                                                                                      | 'literal'
                                                                                      | 'claim',
                                                                                  value:
                                                                                      event.target.value === 'claim'
                                                                                          ? 'id'
                                                                                          : '',
                                                                              }
                                                                            : item,
                                                                    ),
                                                                )
                                                            }
                                                            className="focus-ring h-8 rounded-[7px] border border-line-strong bg-input-bg px-2 text-[12px] text-foreground"
                                                        >
                                                            <option value="literal">literal value</option>
                                                            <option value="claim">current user</option>
                                                        </select>
                                                        <input
                                                            type="text"
                                                            disabled={row.mode === 'claim'}
                                                            value={row.mode === 'claim' ? 'user.id' : row.value}
                                                            onChange={(event) =>
                                                                syncFiltersFromSentences(
                                                                    filterRows.map((item, i) =>
                                                                        i === idx
                                                                            ? { ...item, value: event.target.value }
                                                                            : item,
                                                                    ),
                                                                )
                                                            }
                                                            placeholder="published"
                                                            className="focus-ring h-8 rounded-[7px] border border-line-strong bg-input-bg px-2.5 font-mono text-[12px] text-foreground disabled:opacity-60"
                                                        />
                                                    </div>
                                                )}
                                            </div>
                                        ))
                                    )}

                                    {ruleForm.data.filters_json && (
                                        <pre className="overflow-x-auto rounded-[8px] border border-line bg-code-bg p-2.5 font-mono text-[11.5px] text-muted">
                                            {ruleForm.data.filters_json}
                                        </pre>
                                    )}
                                </div>
                            ) : (
                                <textarea
                                    rows={4}
                                    value={ruleForm.data.filters_json}
                                    onChange={(event) => ruleForm.setData('filters_json', event.target.value)}
                                    placeholder='[{ "field": "status", "operator": "eq", "value": "published" }]'
                                    className="focus-ring w-full rounded-[9px] border border-line-strong bg-code-bg p-2.5 font-mono text-[12px] text-foreground"
                                />
                            )}
                            {ruleForm.errors.filters_json && (
                                <p className="text-[12px] text-danger">{ruleForm.errors.filters_json}</p>
                            )}
                        </section>

                        {/* Sentence-first Write Checks (for create / update) */}
                        {(editingCell.action === 'create' || editingCell.action === 'update') && (
                            <>
                                <hr className="border-line" />
                                <section className="space-y-3">
                                    <div className="flex items-center justify-between">
                                        <h3 className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">
                                            Write checks
                                        </h3>
                                        {!rawDslMode && (
                                            <button
                                                type="button"
                                                onClick={() =>
                                                    syncChecksFromSentences([
                                                        ...checkRows,
                                                        {
                                                            field: editingCell.resource.fields[0] ?? 'author_id',
                                                            mode: 'claim',
                                                            value: 'id',
                                                        },
                                                    ])
                                                }
                                                className="text-[12px] font-medium text-foreground hover:underline"
                                            >
                                                + Add check
                                            </button>
                                        )}
                                    </div>

                                    {!rawDslMode ? (
                                        <div className="space-y-2.5">
                                            {checkRows.length === 0 ? (
                                                <p className="text-[12.5px] text-muted">
                                                    No write checks — writes accept any valid field value.
                                                </p>
                                            ) : (
                                                checkRows.map((row, idx) => (
                                                    <div
                                                        key={idx}
                                                        className="space-y-2 rounded-[10px] border border-line bg-surface-subtle p-3"
                                                    >
                                                        <div className="flex items-center justify-between text-[12px] text-muted">
                                                            <span>Require written value to match</span>
                                                            <button
                                                                type="button"
                                                                aria-label="Remove write check"
                                                                onClick={() =>
                                                                    syncChecksFromSentences(
                                                                        checkRows.filter((_, i) => i !== idx),
                                                                    )
                                                                }
                                                                className="rounded p-0.5 text-faint hover:text-danger"
                                                            >
                                                                <XIcon className="size-3.5" />
                                                            </button>
                                                        </div>
                                                        <div className="grid grid-cols-3 gap-2">
                                                            <select
                                                                value={row.field}
                                                                onChange={(event) =>
                                                                    syncChecksFromSentences(
                                                                        checkRows.map((item, i) =>
                                                                            i === idx
                                                                                ? { ...item, field: event.target.value }
                                                                                : item,
                                                                        ),
                                                                    )
                                                                }
                                                                className="focus-ring h-8 rounded-[7px] border border-line-strong bg-input-bg px-2 font-mono text-[12px] text-foreground"
                                                            >
                                                                {editingCell.resource.fields.map((field) => (
                                                                    <option key={field} value={field}>
                                                                        {field}
                                                                    </option>
                                                                ))}
                                                            </select>
                                                            <select
                                                                value={row.mode}
                                                                onChange={(event) =>
                                                                    syncChecksFromSentences(
                                                                        checkRows.map((item, i) =>
                                                                            i === idx
                                                                                ? {
                                                                                      ...item,
                                                                                      mode: event.target.value as
                                                                                          | 'literal'
                                                                                          | 'claim',
                                                                                      value:
                                                                                          event.target.value === 'claim'
                                                                                              ? 'id'
                                                                                              : '',
                                                                                  }
                                                                                : item,
                                                                        ),
                                                                    )
                                                                }
                                                                className="focus-ring h-8 rounded-[7px] border border-line-strong bg-input-bg px-2 text-[12px] text-foreground"
                                                            >
                                                                <option value="claim">current user</option>
                                                                <option value="literal">literal value</option>
                                                            </select>
                                                            <input
                                                                type="text"
                                                                disabled={row.mode === 'claim'}
                                                                value={row.mode === 'claim' ? 'user.id' : row.value}
                                                                onChange={(event) =>
                                                                    syncChecksFromSentences(
                                                                        checkRows.map((item, i) =>
                                                                            i === idx
                                                                                ? { ...item, value: event.target.value }
                                                                                : item,
                                                                        ),
                                                                    )
                                                                }
                                                                className="focus-ring h-8 rounded-[7px] border border-line-strong bg-input-bg px-2 font-mono text-[12px] text-foreground disabled:opacity-60"
                                                            />
                                                        </div>
                                                    </div>
                                                ))
                                            )}

                                            {ruleForm.data.checks_json && (
                                                <pre className="overflow-x-auto rounded-[8px] border border-line bg-code-bg p-2.5 font-mono text-[11.5px] text-muted">
                                                    {ruleForm.data.checks_json}
                                                </pre>
                                            )}
                                        </div>
                                    ) : (
                                        <textarea
                                            rows={4}
                                            value={ruleForm.data.checks_json}
                                            onChange={(event) => ruleForm.setData('checks_json', event.target.value)}
                                            placeholder='[{ "field": "author_id", "claim": "id" }]'
                                            className="focus-ring w-full rounded-[9px] border border-line-strong bg-code-bg p-2.5 font-mono text-[12px] text-foreground"
                                        />
                                    )}
                                    {ruleForm.errors.checks_json && (
                                        <p className="text-[12px] text-danger">{ruleForm.errors.checks_json}</p>
                                    )}
                                </section>
                            </>
                        )}

                        <label className="block space-y-1.5 text-[13px]">
                            <span className="font-medium text-soft">Rule note (optional)</span>
                            <input
                                type="text"
                                value={ruleForm.data.description}
                                onChange={(event) => ruleForm.setData('description', event.target.value)}
                                placeholder="Why this role holds this grant"
                                className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13px] text-foreground"
                            />
                        </label>
                    </form>
                )}
            </SlideOverDrawer>

            {/* New Role Drawer */}
            <SlideOverDrawer
                open={newRoleOpen}
                onClose={() => setNewRoleOpen(false)}
                title="New role"
                subtitle="Roles group permissions and can be assigned to any user."
                footer={
                    <>
                        <span />
                        <div className="flex items-center gap-2">
                            <ConsoleButton variant="secondary" size="sm" onClick={() => setNewRoleOpen(false)}>
                                Cancel
                            </ConsoleButton>
                            <ConsoleButton
                                variant="primary"
                                size="sm"
                                type="submit"
                                form="new-role-form"
                                processing={roleForm.processing}
                            >
                                Create role
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="new-role-form" onSubmit={submitCreateRole} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Role name</span>
                        <input
                            type="text"
                            required
                            value={roleForm.data.name}
                            onChange={(event) => roleForm.setData('name', event.target.value)}
                            placeholder="editor"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13.5px] text-foreground"
                        />
                        {roleForm.errors.name && (
                            <span className="block text-[12px] text-danger">{roleForm.errors.name}</span>
                        )}
                    </label>
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Description</span>
                        <textarea
                            rows={3}
                            value={roleForm.data.description}
                            onChange={(event) => roleForm.setData('description', event.target.value)}
                            placeholder="Editorial authors who can draft and publish articles"
                            className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3 py-2 text-[13.5px] text-foreground"
                        />
                    </label>
                </form>
            </SlideOverDrawer>

            {/* Edit Role Drawer */}
            <SlideOverDrawer
                open={editRoleOpen}
                onClose={() => setEditRoleOpen(false)}
                title={activeRole ? `Edit ${activeRole.name}` : 'Edit role'}
                monoTitle
                footer={
                    activeRole && (
                        <>
                            {!activeRole.isAdmin ? (
                                <ConsoleButton variant="danger" size="sm" onClick={() => setDeleteRoleOpen(true)}>
                                    Soft Delete role
                                </ConsoleButton>
                            ) : (
                                <span className="text-[12px] text-faint">Protected admin role</span>
                            )}
                            <div className="flex items-center gap-2">
                                <ConsoleButton variant="secondary" size="sm" onClick={() => setEditRoleOpen(false)}>
                                    Cancel
                                </ConsoleButton>
                                <ConsoleButton
                                    variant="primary"
                                    size="sm"
                                    type="submit"
                                    form="edit-role-form"
                                    processing={roleForm.processing}
                                >
                                    Save role
                                </ConsoleButton>
                            </div>
                        </>
                    )
                }
            >
                <form id="edit-role-form" onSubmit={submitEditRole} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Role name</span>
                        <input
                            type="text"
                            required
                            value={roleForm.data.name}
                            onChange={(event) => roleForm.setData('name', event.target.value)}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13.5px] text-foreground"
                        />
                        {roleForm.errors.name && (
                            <span className="block text-[12px] text-danger">{roleForm.errors.name}</span>
                        )}
                    </label>
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Description</span>
                        <textarea
                            rows={3}
                            value={roleForm.data.description}
                            onChange={(event) => roleForm.setData('description', event.target.value)}
                            className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3 py-2 text-[13.5px] text-foreground"
                        />
                    </label>
                </form>
            </SlideOverDrawer>

            <ConfirmDialog
                open={Boolean(revokeTarget)}
                onClose={() => setRevokeTarget(null)}
                onConfirm={confirmRevoke}
                title="Revoke access?"
                targetLabel={
                    revokeTarget && activeRole
                        ? `${activeRole.name} · ${revokeTarget.action} ${revokeTarget.resourceName}`
                        : ''
                }
                description="This role will immediately lose this permission across API, MCP, and Console requests."
                confirmLabel="Revoke access"
                processing={revoking}
            />

            <ConfirmDialog
                open={deleteRoleOpen}
                onClose={() => setDeleteRoleOpen(false)}
                onConfirm={confirmDeleteRole}
                title="Soft Delete role?"
                targetLabel={activeRole?.name ?? ''}
                description="Users assigned this role will immediately stop inheriting its permissions."
                confirmLabel="Soft Delete"
                processing={deletingRole}
            />
        </ConsoleLayout>
    );
}
