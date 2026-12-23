import { Link, router, useForm } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { PageHeader } from '../../../components/console/PageHeader';
import { RoleBadge } from '../../../components/console/RoleBadge';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { StatusPill } from '../../../components/console/StatusPill';
import { formatResourceName } from '../../../components/console/format';
import {
    BookOpenIcon,
    CheckIcon,
    ClockListIcon,
    CopyIcon,
    ExternalLinkIcon,
    FileCodeIcon,
    ShieldIcon,
} from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { ResourceDetailDto } from '../../../types/console';

interface RoleAccessRow {
    roleName: string;
    actions: string[];
    isAnonymous: boolean;
}

interface ResourceActivityRow {
    id: string;
    action: string;
    actor: string;
    source: string;
    summary: string;
    occurredAt: string;
}

interface Props {
    resource: ResourceDetailDto;
    fieldCount: number;
    tableExists: boolean;
    roleAccess: RoleAccessRow[];
    recentActivity: ResourceActivityRow[];
    docsEnabled: boolean;
}

interface ToggleRowProps {
    label: string;
    description: string;
    checked: boolean;
    onChange: (next: boolean) => void;
}

function ToggleRow({ label, description, checked, onChange }: ToggleRowProps) {
    return (
        <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div className="min-w-0">
                <p className="text-[13.5px] font-medium text-foreground">{label}</p>
                <p className="mt-0.5 text-[12.5px] text-muted">{description}</p>
            </div>
            <button
                type="button"
                role="switch"
                aria-checked={checked}
                aria-label={label}
                onClick={() => onChange(!checked)}
                className={`focus-ring relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border transition-colors ${
                    checked ? 'border-foreground bg-foreground' : 'border-line-strong bg-surface'
                }`}
            >
                <span
                    className={`inline-block size-3.5 rounded-full transition-transform ${
                        checked ? 'translate-x-[18px] bg-bg' : 'translate-x-[2px] bg-muted'
                    }`}
                />
            </button>
        </div>
    );
}

const METHOD_STYLES: Record<string, string> = {
    GET: 'border-success/25 bg-success/10 text-success',
    POST: 'border-info/25 bg-info/10 text-info',
    PATCH: 'border-warning/30 bg-warning/10 text-warning',
    DELETE: 'border-danger/30 bg-danger/10 text-danger',
};

const ACTION_ORDER = ['create', 'read', 'update', 'delete'] as const;

export default function ResourceSettings({
    resource,
    fieldCount,
    tableExists,
    roleAccess,
    recentActivity,
    docsEnabled,
}: Props) {
    const [deleteOpen, setDeleteOpen] = useState(false);
    const [deleting, setDeleting] = useState(false);
    const [copiedKey, setCopiedKey] = useState<string | null>(null);

    const form = useForm({
        description: resource.description ?? '',
        enabled: resource.enabled,
        read_only: resource.readOnly,
        allow_anonymous_access: resource.allowAnonymousAccess,
    });

    const copyText = (key: string, value: string) => {
        void navigator.clipboard?.writeText(value);
        setCopiedKey(key);
        window.setTimeout(() => {
            setCopiedKey((current) => (current === key ? null : current));
        }, 1600);
    };

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.patch(`/console/resources/${encodeURIComponent(resource.name)}`, {
            preserveScroll: true,
        });
    };

    const confirmDelete = () => {
        setDeleting(true);
        router.delete(`/console/resources/${encodeURIComponent(resource.name)}`, {
            onFinish: () => {
                setDeleting(false);
                setDeleteOpen(false);
            },
        });
    };

    const resourceTitle = formatResourceName(resource.name);

    const endpoints = useMemo(() => {
        const enabled = form.data.enabled;
        const writable = enabled && !form.data.read_only;
        return [
            { method: 'GET', path: `/v1/${resource.name}`, label: 'List records', active: enabled },
            { method: 'GET', path: `/v1/${resource.name}/{id}`, label: 'Fetch record', active: enabled },
            { method: 'POST', path: `/v1/${resource.name}`, label: 'Create record', active: writable },
            { method: 'PATCH', path: `/v1/${resource.name}/{id}`, label: 'Update record', active: writable },
            { method: 'DELETE', path: `/v1/${resource.name}/{id}`, label: 'Soft-delete record', active: writable },
        ];
    }, [resource.name, form.data.enabled, form.data.read_only]);

    const mcpTools = useMemo(() => {
        const enabled = form.data.enabled;
        const writable = enabled && !form.data.read_only;
        return [
            { name: 'list_records', active: enabled },
            { name: 'get_record', active: enabled },
            { name: 'create_record', active: writable },
            { name: 'update_record', active: writable },
            { name: 'delete_record', active: writable },
        ];
    }, [form.data.enabled, form.data.read_only]);

    const tomlSnippet = useMemo(() => {
        const lines = ['[[resources]]', `name = "${resource.name}"`];
        const trimmedDescription = form.data.description.trim();
        if (trimmedDescription) {
            lines.push(`description = ${JSON.stringify(trimmedDescription)}`);
        }
        lines.push(`enabled = ${form.data.enabled}`);
        lines.push(`readOnly = ${form.data.read_only}`);
        lines.push(`allowAnonymousAccess = ${form.data.allow_anonymous_access}`);
        return lines.join('\n');
    }, [
        resource.name,
        form.data.description,
        form.data.enabled,
        form.data.read_only,
        form.data.allow_anonymous_access,
    ]);

    return (
        <ConsoleLayout
            title={`${resourceTitle} settings`}
            breadcrumbs={[
                { label: 'Resources', href: '/console/resources' },
                { label: resourceTitle, href: `/console/resources/${encodeURIComponent(resource.name)}/records` },
                { label: 'Settings' },
            ]}
            topBarActions={
                docsEnabled ? (
                    <a
                        href={`/docs/${encodeURIComponent(resource.name)}`}
                        target="_blank"
                        rel="noreferrer"
                        className="focus-ring inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-line bg-surface px-3 text-[13px] font-medium text-foreground transition-colors hover:border-line-strong hover:bg-surface-subtle"
                    >
                        <BookOpenIcon className="size-3.5 text-muted" />
                        API Docs
                        <ExternalLinkIcon className="size-3 text-faint" />
                    </a>
                ) : undefined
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
                subtitle="Configure visibility, write mode, API exposure, and lifecycle controls for this resource."
            />

            <div className="mt-5">
                <SegmentedControl>
                    <SegmentedTab
                        label="Records"
                        count={resource.recordCount}
                        active={false}
                        href={`/console/resources/${encodeURIComponent(resource.name)}/records`}
                    />
                    <SegmentedTab
                        label="Schema"
                        count={fieldCount}
                        active={false}
                        href={`/console/resources/${encodeURIComponent(resource.name)}`}
                    />
                    <SegmentedTab
                        label="Settings"
                        active
                        href={`/console/resources/${encodeURIComponent(resource.name)}/settings`}
                    />
                </SegmentedControl>
            </div>

            <div className="mt-6 flex flex-col gap-6 lg:flex-row lg:items-start">
                {/* Main left column */}
                <div className="min-w-0 flex-1 space-y-6">
                    <form onSubmit={submit} className="rounded-[14px] border border-line bg-surface">
                        <div className="border-b border-line px-6 py-4">
                            <h2 className="text-[14.5px] font-semibold text-foreground">General &amp; access</h2>
                            <p className="mt-0.5 text-[12.5px] text-muted">
                                Changes take effect immediately and invalidate the live registry cache.
                            </p>
                        </div>

                        <div className="space-y-5 p-6">
                            <div className="grid gap-4 sm:grid-cols-2">
                                <div className="space-y-1.5 text-[13px]">
                                    <span className="block font-medium text-soft">Resource slug</span>
                                    <div className="flex h-9 items-center justify-between gap-2 rounded-[9px] border border-line bg-surface-subtle px-3">
                                        <span className="truncate font-mono text-[13px] text-foreground">
                                            {resource.name}
                                        </span>
                                        <button
                                            type="button"
                                            onClick={() => copyText('slug', resource.name)}
                                            className="focus-ring inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-muted hover:text-foreground"
                                        >
                                            {copiedKey === 'slug' ? (
                                                <CheckIcon className="size-3 text-success" />
                                            ) : (
                                                <CopyIcon className="size-3" />
                                            )}
                                        </button>
                                    </div>
                                    <p className="text-[11.5px] text-faint">
                                        Immutable API identifier and Postgres table name.
                                    </p>
                                </div>

                                <div className="space-y-1.5 text-[13px]">
                                    <span className="block font-medium text-soft">Base REST path</span>
                                    <div className="flex h-9 items-center justify-between gap-2 rounded-[9px] border border-line bg-surface-subtle px-3">
                                        <span className="truncate font-mono text-[13px] text-foreground">
                                            /v1/{resource.name}
                                        </span>
                                        <button
                                            type="button"
                                            onClick={() => copyText('path', `/v1/${resource.name}`)}
                                            className="focus-ring inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-muted hover:text-foreground"
                                        >
                                            {copiedKey === 'path' ? (
                                                <CheckIcon className="size-3 text-success" />
                                            ) : (
                                                <CopyIcon className="size-3" />
                                            )}
                                        </button>
                                    </div>
                                    <p className="text-[11.5px] text-faint">JSON:API v1.0 collection endpoint.</p>
                                </div>
                            </div>

                            <label className="block space-y-1.5 text-[13px]">
                                <span className="font-medium text-soft">Description</span>
                                <textarea
                                    rows={3}
                                    value={form.data.description}
                                    onChange={(event) => form.setData('description', event.target.value)}
                                    placeholder="Describe what this resource represents in OpenAPI docs and MCP tool descriptions"
                                    className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3 py-2 text-[13.5px] text-foreground placeholder:text-faint"
                                />
                                {form.errors.description && (
                                    <span className="block text-[12px] text-danger">{form.errors.description}</span>
                                )}
                            </label>

                            <div className="divide-y divide-line rounded-[10px] border border-line bg-surface-subtle">
                                <ToggleRow
                                    label="Enabled"
                                    description={`Expose /v1/${resource.name} in the REST API, MCP server, and OpenAPI schema.`}
                                    checked={form.data.enabled}
                                    onChange={(next) => form.setData('enabled', next)}
                                />
                                <ToggleRow
                                    label="Read-only"
                                    description="Prevent create, update, and delete operations across REST API, MCP, and Console."
                                    checked={form.data.read_only}
                                    onChange={(next) => form.setData('read_only', next)}
                                />
                                <ToggleRow
                                    label="Allow anonymous access"
                                    description="Allow unauthenticated API requests to use grants attached to the public role."
                                    checked={form.data.allow_anonymous_access}
                                    onChange={(next) => form.setData('allow_anonymous_access', next)}
                                />
                            </div>
                        </div>

                        <div className="flex items-center justify-between gap-3 border-t border-line bg-surface-subtle/50 px-6 py-3.5">
                            <span className="text-[12px] text-muted">
                                {form.isDirty ? 'Unsaved changes — preview updated below.' : 'All settings saved.'}
                            </span>
                            <div className="flex items-center gap-2">
                                {form.isDirty && (
                                    <ConsoleButton variant="ghost" size="sm" type="button" onClick={() => form.reset()}>
                                        Reset
                                    </ConsoleButton>
                                )}
                                <ConsoleButton variant="primary" size="sm" type="submit" processing={form.processing}>
                                    Save settings
                                </ConsoleButton>
                            </div>
                        </div>
                    </form>

                    {/* REST API & MCP surface preview */}
                    <section className="rounded-[14px] border border-line bg-surface">
                        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-6 py-4">
                            <div>
                                <h2 className="text-[14.5px] font-semibold text-foreground">API &amp; MCP surface</h2>
                                <p className="mt-0.5 text-[12.5px] text-muted">
                                    Active operations based on this resource&apos;s enabled and read-only flags.
                                </p>
                            </div>
                            {docsEnabled && form.data.enabled && (
                                <a
                                    href={`/docs/${encodeURIComponent(resource.name)}`}
                                    target="_blank"
                                    rel="noreferrer"
                                    className="inline-flex items-center gap-1 text-[12.5px] font-medium text-muted transition-colors hover:text-foreground"
                                >
                                    Open docs
                                    <ExternalLinkIcon className="size-3" />
                                </a>
                            )}
                        </div>

                        <div className="divide-y divide-line">
                            {endpoints.map((endpoint) => (
                                <div
                                    key={`${endpoint.method}-${endpoint.path}`}
                                    className={`flex items-center justify-between gap-3 px-6 py-2.5 text-[13px] ${
                                        endpoint.active ? '' : 'opacity-45'
                                    }`}
                                >
                                    <div className="flex min-w-0 items-center gap-3">
                                        <span
                                            className={`inline-flex w-14 shrink-0 justify-center rounded-[5px] border px-1.5 py-0.5 font-mono text-[10.5px] font-semibold ${
                                                endpoint.active
                                                    ? METHOD_STYLES[endpoint.method]
                                                    : 'border-line bg-surface-subtle text-faint'
                                            }`}
                                        >
                                            {endpoint.method}
                                        </span>
                                        <span
                                            className={`truncate font-mono text-[12.5px] ${
                                                endpoint.active ? 'text-foreground' : 'text-faint line-through'
                                            }`}
                                        >
                                            {endpoint.path}
                                        </span>
                                    </div>
                                    <span className="shrink-0 text-[12px] text-muted">
                                        {endpoint.active
                                            ? endpoint.label
                                            : form.data.enabled
                                              ? 'Disabled (read-only)'
                                              : 'Resource disabled'}
                                    </span>
                                </div>
                            ))}
                        </div>

                        <div className="border-t border-line bg-surface-subtle/50 px-6 py-3.5">
                            <p className="text-[11.5px] font-medium tracking-[0.04em] text-faint uppercase">
                                MCP record tools (
                                <span className="font-mono lowercase">resource: &quot;{resource.name}&quot;</span>)
                            </p>
                            <div className="mt-2 flex flex-wrap gap-1.5">
                                {mcpTools.map((tool) => (
                                    <span
                                        key={tool.name}
                                        className={`rounded-[6px] border px-2 py-0.5 font-mono text-[11.5px] ${
                                            tool.active
                                                ? 'border-line bg-surface text-foreground'
                                                : 'border-line/60 bg-transparent text-faint line-through'
                                        }`}
                                    >
                                        {tool.name}
                                    </span>
                                ))}
                            </div>
                        </div>
                    </section>

                    {/* Danger zone */}
                    <section className="rounded-[14px] border border-danger/30 bg-surface p-6">
                        <div className="flex flex-col gap-4 sm:flex-row sm:items-start sm:justify-between">
                            <div>
                                <h2 className="text-[14.5px] font-semibold text-foreground">Danger zone</h2>
                                <p className="mt-1 text-[13px] leading-relaxed text-muted">
                                    Soft-deleting <span className="font-mono text-foreground">{resource.name}</span>{' '}
                                    removes it from the active REST API, MCP server, and Console navigation while
                                    preserving its immutable audit history in the ledger.
                                </p>
                                <p className="mt-2 font-mono text-[11.5px] text-faint">
                                    Impact: {fieldCount} bound field{fieldCount === 1 ? '' : 's'} ·{' '}
                                    {resource.recordCount} live record{resource.recordCount === 1 ? '' : 's'} you can
                                    read · {roleAccess.length} role{roleAccess.length === 1 ? '' : 's'} with grants
                                </p>
                            </div>
                            <ConsoleButton
                                variant="danger"
                                size="sm"
                                className="shrink-0"
                                onClick={() => setDeleteOpen(true)}
                            >
                                Soft Delete resource
                            </ConsoleButton>
                        </div>
                    </section>
                </div>

                {/* Right contextual rail */}
                <aside className="w-full shrink-0 space-y-4 lg:w-[340px]">
                    {/* Metadata card */}
                    <section className="rounded-[14px] border border-line bg-surface p-4">
                        <h3 className="text-[12px] font-semibold tracking-[0.04em] text-faint uppercase">
                            Resource overview
                        </h3>
                        <dl className="mt-3 space-y-2.5 text-[12.5px]">
                            <div className="flex items-center justify-between gap-2">
                                <dt className="text-muted">Resource ID</dt>
                                <dd className="flex items-center gap-1.5 font-mono text-[11.5px] text-foreground">
                                    <span>{resource.id.slice(0, 8)}…</span>
                                    <button
                                        type="button"
                                        onClick={() => copyText('uuid', resource.id)}
                                        title="Copy resource UUID"
                                        className="focus-ring rounded p-0.5 text-muted hover:text-foreground"
                                    >
                                        {copiedKey === 'uuid' ? (
                                            <CheckIcon className="size-3 text-success" />
                                        ) : (
                                            <CopyIcon className="size-3" />
                                        )}
                                    </button>
                                </dd>
                            </div>
                            <div className="flex items-center justify-between gap-2">
                                <dt className="text-muted">Backing table</dt>
                                <dd className="flex items-center gap-1.5">
                                    <span className="font-mono text-[12px] text-foreground">
                                        &quot;{resource.name}&quot;
                                    </span>
                                    <StatusPill
                                        label={tableExists ? 'Synced' : 'No table yet'}
                                        tone={tableExists ? 'enabled' : 'neutral'}
                                    />
                                </dd>
                            </div>
                            <div className="flex items-center justify-between gap-2">
                                <dt className="text-muted">Bound fields</dt>
                                <dd className="font-mono text-foreground">{fieldCount}</dd>
                            </div>
                            <div className="flex items-center justify-between gap-2">
                                <dt className="text-muted">Live records you can read</dt>
                                <dd className="font-mono text-foreground">{resource.recordCount}</dd>
                            </div>
                            <div className="flex items-center justify-between gap-2 border-t border-line pt-2.5">
                                <dt className="text-muted">Created</dt>
                                <dd className="font-mono text-[11.5px] text-muted">
                                    {resource.createdAt.slice(0, 19).replace('T', ' ')}
                                </dd>
                            </div>
                            <div className="flex items-center justify-between gap-2">
                                <dt className="text-muted">Updated</dt>
                                <dd className="font-mono text-[11.5px] text-muted">
                                    {resource.updatedAt.slice(0, 19).replace('T', ' ')}
                                </dd>
                            </div>
                        </dl>
                    </section>

                    {/* Role access summary */}
                    <section className="rounded-[14px] border border-line bg-surface p-4">
                        <div className="flex items-center justify-between gap-2">
                            <h3 className="flex items-center gap-1.5 text-[12px] font-semibold tracking-[0.04em] text-faint uppercase">
                                <ShieldIcon className="size-3.5" />
                                Role access
                            </h3>
                            <Link
                                href="/console/permissions"
                                className="text-[12px] font-medium text-muted transition-colors hover:text-foreground"
                            >
                                Manage →
                            </Link>
                        </div>

                        {roleAccess.length === 0 ? (
                            <p className="mt-3 text-[12.5px] leading-relaxed text-muted">
                                No roles have permissions on <span className="font-mono">{resource.name}</span> yet.
                                Grant access in{' '}
                                <Link
                                    href="/console/permissions"
                                    className="text-foreground underline underline-offset-2"
                                >
                                    Roles &amp; Permissions
                                </Link>
                                .
                            </p>
                        ) : (
                            <ul className="mt-3 divide-y divide-line">
                                {roleAccess.map((entry) => (
                                    <li
                                        key={entry.roleName}
                                        className="flex items-center justify-between gap-2 py-2 first:pt-0 last:pb-0"
                                    >
                                        <Link
                                            href={`/console/permissions?role=${encodeURIComponent(entry.roleName)}`}
                                            className="hover:opacity-80"
                                        >
                                            <RoleBadge role={entry.roleName} />
                                        </Link>
                                        <div className="flex items-center gap-1">
                                            {ACTION_ORDER.map((action) => {
                                                const hasAction = entry.actions.includes(action);
                                                return (
                                                    <span
                                                        key={action}
                                                        title={
                                                            hasAction ? `${action} granted` : `${action} not granted`
                                                        }
                                                        className={`inline-flex size-5 items-center justify-center rounded-[5px] border font-mono text-[10px] font-semibold uppercase ${
                                                            hasAction
                                                                ? 'border-success/25 bg-success/10 text-success'
                                                                : 'border-line bg-surface-subtle text-faint opacity-45'
                                                        }`}
                                                    >
                                                        {action[0]}
                                                    </span>
                                                );
                                            })}
                                        </div>
                                    </li>
                                ))}
                            </ul>
                        )}
                    </section>

                    {/* Recent audit ledger activity */}
                    <section className="rounded-[14px] border border-line bg-surface p-4">
                        <div className="flex items-center justify-between gap-2">
                            <h3 className="flex items-center gap-1.5 text-[12px] font-semibold tracking-[0.04em] text-faint uppercase">
                                <ClockListIcon className="size-3.5" />
                                Recent activity
                            </h3>
                            <Link
                                href={`/console/ledger?search=${encodeURIComponent(resource.name)}`}
                                className="text-[12px] font-medium text-muted transition-colors hover:text-foreground"
                            >
                                Ledger →
                            </Link>
                        </div>

                        {recentActivity.length === 0 ? (
                            <p className="mt-3 text-[12.5px] text-muted">No recorded ledger entries yet.</p>
                        ) : (
                            <ul className="mt-3 divide-y divide-line">
                                {recentActivity.map((entry) => (
                                    <li key={entry.id} className="py-2 first:pt-0 last:pb-0">
                                        <div className="flex items-center justify-between gap-2">
                                            <span className="truncate font-mono text-[12px] font-medium text-foreground">
                                                {entry.action}
                                            </span>
                                            <span className="shrink-0 rounded border border-line bg-surface-subtle px-1.5 py-0.2 font-mono text-[10px] text-faint">
                                                {entry.source}
                                            </span>
                                        </div>
                                        <p className="mt-0.5 truncate text-[11.5px] text-muted">
                                            {entry.actor} · {entry.occurredAt.slice(0, 16).replace('T', ' ')}
                                        </p>
                                    </li>
                                ))}
                            </ul>
                        )}
                    </section>

                    {/* Declarative charter.toml snippet */}
                    <section className="rounded-[14px] border border-line bg-surface p-4">
                        <div className="flex items-center justify-between gap-2">
                            <h3 className="flex items-center gap-1.5 text-[12px] font-semibold tracking-[0.04em] text-faint uppercase">
                                <FileCodeIcon className="size-3.5" />
                                charter.toml
                            </h3>
                            <div className="flex items-center gap-2">
                                <button
                                    type="button"
                                    onClick={() => copyText('toml', tomlSnippet)}
                                    className="focus-ring inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11.5px] text-muted hover:text-foreground"
                                >
                                    {copiedKey === 'toml' ? (
                                        <>
                                            <CheckIcon className="size-3 text-success" />
                                            Copied
                                        </>
                                    ) : (
                                        <>
                                            <CopyIcon className="size-3" />
                                            Copy
                                        </>
                                    )}
                                </button>
                                <Link
                                    href="/console/config"
                                    className="text-[12px] font-medium text-muted transition-colors hover:text-foreground"
                                >
                                    Full config →
                                </Link>
                            </div>
                        </div>
                        <pre className="mt-2.5 overflow-x-auto rounded-[9px] border border-line bg-code-bg p-3 font-mono text-[11.5px] leading-relaxed text-soft">
                            {tomlSnippet}
                        </pre>
                    </section>
                </aside>
            </div>

            <ConfirmDialog
                open={deleteOpen}
                onClose={() => setDeleteOpen(false)}
                onConfirm={confirmDelete}
                title="Soft Delete resource?"
                targetLabel={resource.name}
                description="This resource will immediately stop serving API traffic and disappear from the console sidebar."
                confirmLabel="Soft Delete"
                processing={deleting}
            />
        </ConsoleLayout>
    );
}
