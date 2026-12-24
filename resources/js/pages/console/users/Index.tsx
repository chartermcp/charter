import { router, useForm } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { FilterInput } from '../../../components/console/FilterInput';
import { PageHeader } from '../../../components/console/PageHeader';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { UserTableRow } from '../../../components/console/UserTableRow';
import { MoreHorizontalIcon, PlusIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { UserRowDto } from '../../../types/console';

interface RoleOption {
    id: string;
    name: string;
}

interface Props {
    users: UserRowDto[];
    roles: RoleOption[];
    adminRole: string;
}

function defaultBulkRoleId(roles: RoleOption[], adminRole: string): string {
    const userRole = roles.find((role) => role.name === 'user');
    if (userRole) {
        return userRole.id;
    }
    return roles.find((role) => role.name !== adminRole)?.id ?? '';
}

export default function UsersIndex({ users, roles, adminRole }: Props) {
    const [search, setSearch] = useState('');
    const [chipFilter, setChipFilter] = useState<string>('all');
    const [selectedIds, setSelectedIds] = useState<string[]>([]);
    const [bulkRoleId, setBulkRoleId] = useState<string>(() => defaultBulkRoleId(roles, adminRole));
    const [overflowOpen, setOverflowOpen] = useState(false);

    const [drawerOpen, setDrawerOpen] = useState(false);
    const [editing, setEditing] = useState<UserRowDto | null>(null);
    const [revokeConfirmIds, setRevokeConfirmIds] = useState<string[] | null>(null);
    const [revokeConfirmLabel, setRevokeConfirmLabel] = useState('');
    const [bulkBusy, setBulkBusy] = useState(false);

    const form = useForm({
        name: '',
        email: '',
        password: '',
        role_ids: [] as string[],
    });

    const filtered = useMemo(() => {
        const query = search.trim().toLowerCase();
        return users.filter((user) => {
            if (chipFilter === 'no-tokens' && user.activeTokens > 0) {
                return false;
            }
            if (chipFilter === 'invited' && user.status !== 'invited') {
                return false;
            }
            if (chipFilter !== 'all' && chipFilter !== 'no-tokens' && chipFilter !== 'invited') {
                if (!user.roles.includes(chipFilter)) {
                    return false;
                }
            }
            if (!query) {
                return true;
            }
            return (
                user.name.toLowerCase().includes(query) ||
                user.email.toLowerCase().includes(query) ||
                user.roles.some((role) => role.toLowerCase().includes(query))
            );
        });
    }, [users, search, chipFilter]);

    const allVisibleSelected = filtered.length > 0 && filtered.every((user) => selectedIds.includes(user.id));

    const toggleSelectAll = () => {
        if (allVisibleSelected) {
            setSelectedIds([]);
        } else {
            setSelectedIds(filtered.map((user) => user.id));
        }
    };

    const toggleSelectOne = (id: string) => {
        setSelectedIds((prev) => (prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id]));
    };

    const openCreate = () => {
        setEditing(null);
        form.setData({ name: '', email: '', password: '', role_ids: [] });
        form.clearErrors();
        setDrawerOpen(true);
    };

    const openEdit = (user: UserRowDto) => {
        setEditing(user);
        const roleIds = roles.filter((role) => user.roles.includes(role.name)).map((role) => role.id);
        form.setData({
            name: user.name,
            email: user.email,
            password: '',
            role_ids: roleIds,
        });
        form.clearErrors();
        setDrawerOpen(true);
    };

    const toggleFormRole = (roleId: string) => {
        const current = form.data.role_ids;
        form.setData(
            'role_ids',
            current.includes(roleId) ? current.filter((id) => id !== roleId) : [...current, roleId],
        );
    };

    const submitUser = (event: React.FormEvent) => {
        event.preventDefault();
        if (editing) {
            form.patch(`/console/users/${editing.id}`, {
                preserveScroll: true,
                onSuccess: () => setDrawerOpen(false),
            });
        } else {
            form.post('/console/users', {
                preserveScroll: true,
                onSuccess: () => setDrawerOpen(false),
            });
        }
    };

    const runBulkRole = (action: 'assign_role' | 'revoke_role') => {
        if (!bulkRoleId || selectedIds.length === 0) {
            return;
        }
        setBulkBusy(true);
        router.post(
            '/console/users/bulk',
            { action, user_ids: selectedIds, role_id: bulkRoleId },
            {
                preserveScroll: true,
                onFinish: () => {
                    setBulkBusy(false);
                    setSelectedIds([]);
                },
            },
        );
    };

    const confirmRevokeTokens = () => {
        if (!revokeConfirmIds || revokeConfirmIds.length === 0) {
            return;
        }
        setBulkBusy(true);
        router.post(
            '/console/users/bulk',
            { action: 'revoke_tokens', user_ids: revokeConfirmIds },
            {
                preserveScroll: true,
                onFinish: () => {
                    setBulkBusy(false);
                    setRevokeConfirmIds(null);
                    setSelectedIds([]);
                },
            },
        );
    };

    return (
        <ConsoleLayout
            title="Users"
            breadcrumbs={[{ label: 'Access Control' }, { label: 'Users' }]}
            topBarActions={
                <div className="relative flex items-center gap-2">
                    <div className="relative">
                        <ConsoleButton
                            variant="secondary"
                            size="sm"
                            aria-label="More actions"
                            onClick={() => setOverflowOpen((prev) => !prev)}
                        >
                            <MoreHorizontalIcon className="size-4" />
                        </ConsoleButton>
                        {overflowOpen && (
                            <>
                                <div
                                    aria-hidden
                                    onClick={() => setOverflowOpen(false)}
                                    className="fixed inset-0 z-10"
                                />
                                <div className="absolute right-0 top-10 z-20 w-48 overflow-hidden rounded-[10px] border border-line bg-surface p-1 shadow-[0_12px_32px_rgba(0,0,0,0.16)]">
                                    <a
                                        href="/console/config/export"
                                        onClick={() => setOverflowOpen(false)}
                                        className="flex w-full items-center rounded-[7px] px-2.5 py-1.5 text-[13px] text-foreground hover:bg-surface-subtle"
                                    >
                                        Export charter.toml
                                    </a>
                                </div>
                            </>
                        )}
                    </div>
                    <ConsoleButton variant="primary" size="sm" onClick={openCreate}>
                        <PlusIcon className="size-3.5" />
                        New user
                    </ConsoleButton>
                </div>
            }
        >
            <PageHeader title="Users" subtitle="Manage user accounts, role memberships, and active API tokens." />

            {/* Filter chips + search */}
            <div className="mt-5 flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-1.5">
                    {[
                        { id: 'all', label: `All (${users.length})` },
                        ...roles.map((role) => ({ id: role.name, label: role.name })),
                        { id: 'no-tokens', label: '0 active tokens' },
                        { id: 'invited', label: 'Invited' },
                    ].map((chip) => (
                        <button
                            key={chip.id}
                            type="button"
                            onClick={() => setChipFilter(chip.id)}
                            className={`focus-ring rounded-full border px-2.5 py-1 text-[12px] font-medium transition-colors ${
                                chipFilter === chip.id
                                    ? 'border-foreground bg-foreground text-ink'
                                    : 'border-line bg-surface text-muted hover:border-line-strong hover:text-foreground'
                            }`}
                        >
                            {chip.label}
                        </button>
                    ))}
                </div>

                <FilterInput
                    value={search}
                    onChange={setSearch}
                    placeholder="Filter users..."
                    className="w-full sm:w-64"
                />
            </div>

            {/* Active contextual bulk-action bar */}
            {selectedIds.length > 0 && (
                <div className="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-[11px] border border-line-strong bg-surface px-4 py-2.5 shadow-xs">
                    <span className="text-[13px] font-medium text-foreground">
                        {selectedIds.length} {selectedIds.length === 1 ? 'user' : 'users'} selected
                    </span>
                    <div className="flex flex-wrap items-center gap-2">
                        {roles.length > 0 && (
                            <>
                                <select
                                    value={bulkRoleId}
                                    aria-label="Role to assign or remove"
                                    onChange={(event) => setBulkRoleId(event.target.value)}
                                    className="focus-ring h-8 rounded-[8px] border border-line-strong bg-input-bg px-2.5 font-mono text-[12.5px] text-foreground"
                                >
                                    {!bulkRoleId && <option value="">Select a role</option>}
                                    {roles.map((role) => (
                                        <option key={role.id} value={role.id}>
                                            {role.name}
                                        </option>
                                    ))}
                                </select>
                                <ConsoleButton
                                    variant="secondary"
                                    size="sm"
                                    disabled={bulkBusy}
                                    onClick={() => runBulkRole('assign_role')}
                                >
                                    Assign role
                                </ConsoleButton>
                                <ConsoleButton
                                    variant="secondary"
                                    size="sm"
                                    disabled={bulkBusy}
                                    onClick={() => runBulkRole('revoke_role')}
                                >
                                    Remove role
                                </ConsoleButton>
                            </>
                        )}
                        <ConsoleButton
                            variant="danger"
                            size="sm"
                            disabled={bulkBusy}
                            onClick={() => {
                                setRevokeConfirmIds(selectedIds);
                                setRevokeConfirmLabel(`${selectedIds.length} selected user(s)`);
                            }}
                        >
                            Revoke tokens
                        </ConsoleButton>
                        <ConsoleButton variant="ghost" size="sm" onClick={() => setSelectedIds([])}>
                            Clear
                        </ConsoleButton>
                    </div>
                </div>
            )}

            {/* Users table */}
            <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                {filtered.length === 0 ? (
                    <div className="px-6 py-14 text-center text-[13.5px] text-muted">No users match this filter.</div>
                ) : (
                    <div className="overflow-x-auto">
                        <table className="w-full border-collapse text-left text-[13.5px]">
                            <thead>
                                <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                    <th className="w-10 py-2.5 pl-4 pr-2">
                                        <input
                                            type="checkbox"
                                            checked={allVisibleSelected}
                                            aria-label="Select all visible users"
                                            onChange={toggleSelectAll}
                                            className="size-4 rounded border-line-strong accent-foreground"
                                        />
                                    </th>
                                    <th className="py-2.5 pr-4 font-medium">User</th>
                                    <th className="py-2.5 pr-4 font-medium">Roles</th>
                                    <th className="py-2.5 pr-4 font-medium">Tokens</th>
                                    <th className="py-2.5 pr-4 font-medium">Auth</th>
                                    <th className="py-2.5 pr-4 text-right font-medium">Actions</th>
                                </tr>
                            </thead>
                            <tbody>
                                {filtered.map((user) => (
                                    <UserTableRow
                                        key={user.id}
                                        user={user}
                                        selected={selectedIds.includes(user.id)}
                                        onToggleSelect={toggleSelectOne}
                                        onEdit={openEdit}
                                        onRevokeTokens={(target) => {
                                            setRevokeConfirmIds([target.id]);
                                            setRevokeConfirmLabel(target.email);
                                        }}
                                        adminRole={adminRole}
                                    />
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}
            </div>

            {/* Create / Edit User SlideOverDrawer */}
            <SlideOverDrawer
                open={drawerOpen}
                onClose={() => setDrawerOpen(false)}
                title={editing ? editing.name : 'New user'}
                subtitle={editing ? editing.email : 'Create a user account and assign initial roles.'}
                footer={
                    <>
                        <span />
                        <div className="flex items-center gap-2">
                            <ConsoleButton variant="secondary" size="sm" onClick={() => setDrawerOpen(false)}>
                                Cancel
                            </ConsoleButton>
                            <ConsoleButton
                                variant="primary"
                                size="sm"
                                type="submit"
                                form="user-drawer-form"
                                processing={form.processing}
                            >
                                {editing ? 'Save changes' : 'Create user'}
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="user-drawer-form" onSubmit={submitUser} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Name</span>
                        <input
                            type="text"
                            required
                            value={form.data.name}
                            onChange={(event) => form.setData('name', event.target.value)}
                            placeholder="Ada Lovelace"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                        />
                        {form.errors.name && <span className="block text-[12px] text-danger">{form.errors.name}</span>}
                    </label>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Email</span>
                        <input
                            type="email"
                            required
                            value={form.data.email}
                            onChange={(event) => form.setData('email', event.target.value)}
                            placeholder="ada@company.com"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                        />
                        {form.errors.email && (
                            <span className="block text-[12px] text-danger">{form.errors.email}</span>
                        )}
                    </label>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">
                            {editing ? 'New password (optional)' : 'Password'}
                        </span>
                        <input
                            type="password"
                            required={!editing}
                            value={form.data.password}
                            onChange={(event) => form.setData('password', event.target.value)}
                            placeholder={editing ? 'Leave blank to keep existing password' : 'At least 8 characters'}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                        />
                        {form.errors.password && (
                            <span className="block text-[12px] text-danger">{form.errors.password}</span>
                        )}
                    </label>

                    <div className="space-y-2 pt-1">
                        <p className="text-[11.5px] font-semibold tracking-[0.04em] text-faint uppercase">Roles</p>
                        <div className="divide-y divide-line rounded-[10px] border border-line bg-surface-subtle text-[13px]">
                            {roles.map((role) => (
                                <label key={role.id} className="flex items-center justify-between px-3.5 py-2.5">
                                    <span className="font-mono text-[12.5px] text-foreground">{role.name}</span>
                                    <input
                                        type="checkbox"
                                        checked={form.data.role_ids.includes(role.id)}
                                        onChange={() => toggleFormRole(role.id)}
                                        className="size-4 accent-foreground"
                                    />
                                </label>
                            ))}
                        </div>
                    </div>
                </form>
            </SlideOverDrawer>

            <ConfirmDialog
                open={Boolean(revokeConfirmIds)}
                onClose={() => setRevokeConfirmIds(null)}
                onConfirm={confirmRevokeTokens}
                title="Revoke active API tokens?"
                targetLabel={revokeConfirmLabel}
                description="Every active bearer token belonging to the selected user(s) will stop working immediately."
                confirmLabel="Revoke tokens"
                processing={bulkBusy}
            />
        </ConsoleLayout>
    );
}
