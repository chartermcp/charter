import { Link, router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { FilterInput } from '../../../components/console/FilterInput';
import { PageHeader } from '../../../components/console/PageHeader';
import { PaginationFooter } from '../../../components/console/PaginationFooter';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { StatusPill } from '../../../components/console/StatusPill';
import { formatResourceName } from '../../../components/console/format';
import { PlusIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { PaginationMeta } from '../../../types/console';

interface RecordFieldMeta {
    name: string;
    fieldType: string;
    displayName: string | null;
    sortable: boolean;
    searchable: boolean;
    sensitive: boolean;
}

interface RecordRow {
    id: string;
    attributes: Record<string, unknown>;
}

interface Props {
    resource: {
        id: string;
        name: string;
        description: string | null;
        enabled: boolean;
        readOnly: boolean;
        recordCount: number;
        fieldCount: number;
    };
    fields: RecordFieldMeta[];
    records: RecordRow[];
    capabilities: {
        canRead: boolean;
        canCreate: boolean;
        canUpdate: boolean;
        canDelete: boolean;
    };
    readDenied: boolean;
    queryError: string | null;
    filters: {
        search: string;
        sort: string;
        reveal: boolean;
    };
    revealAllowed: boolean;
    revealed: boolean;
    pagination: PaginationMeta;
}

const IDENTIFYING_FIELD_NAMES = new Set(['title', 'name', 'subject', 'sku', 'slug', 'email', 'label', 'full_name']);
const VISIBLE_COLUMN_LIMIT = 5;

function visibleRecordColumns(fields: RecordFieldMeta[]): RecordFieldMeta[] {
    const selected = new Set<string>();

    for (const field of fields) {
        if (field.searchable) {
            selected.add(field.name);
        }
    }
    for (const field of fields) {
        if (IDENTIFYING_FIELD_NAMES.has(field.name)) {
            selected.add(field.name);
        }
    }
    for (const field of fields) {
        if (selected.size >= VISIBLE_COLUMN_LIMIT) {
            break;
        }
        selected.add(field.name);
    }

    if (selected.size > VISIBLE_COLUMN_LIMIT) {
        const ranked = [...fields].sort((left, right) => columnRank(left) - columnRank(right));
        const limited = new Set(ranked.slice(0, VISIBLE_COLUMN_LIMIT).map((field) => field.name));
        return fields.filter((field) => limited.has(field.name));
    }

    return fields.filter((field) => selected.has(field.name));
}

function columnRank(field: RecordFieldMeta): number {
    if (field.searchable) {
        return 0;
    }
    if (IDENTIFYING_FIELD_NAMES.has(field.name)) {
        return 1;
    }
    return 2;
}

function summarizeCell(value: unknown): string {
    if (value === null || value === undefined) {
        return '—';
    }
    if (typeof value === 'boolean') {
        return value ? 'true' : 'false';
    }
    if (typeof value === 'string') {
        return value.length > 56 ? `${value.slice(0, 53)}...` : value;
    }
    if (typeof value === 'number') {
        return String(value);
    }
    const serialized = JSON.stringify(value);
    return serialized.length > 48 ? `${serialized.slice(0, 45)}...` : serialized;
}

export default function RecordsIndex({
    resource,
    fields,
    records,
    capabilities,
    readDenied,
    queryError,
    filters,
    revealAllowed,
    revealed,
    pagination,
}: Props) {
    const [search, setSearch] = useState(filters.search);

    const visibleColumns = visibleRecordColumns(fields);
    const canEditRecords = !resource.readOnly && capabilities.canUpdate;
    const hasSearch = Boolean(search.trim() || filters.search.trim());
    const resourceHasRecords = pagination.total > 0 || resource.recordCount > 0;

    const navigate = (params: Record<string, string | number | undefined>) => {
        router.get(
            `/console/resources/${encodeURIComponent(resource.name)}/records`,
            {
                search: params.search ?? search,
                sort: params.sort ?? filters.sort,
                page: params.page ?? pagination.page,
                per_page: params.per_page ?? pagination.perPage,
                ...(revealed ? { reveal: 'true' } : {}),
            },
            { preserveState: true, preserveScroll: true, replace: true },
        );
    };

    const toggleReveal = () => {
        router.get(
            `/console/resources/${encodeURIComponent(resource.name)}/records`,
            {
                search,
                sort: filters.sort,
                page: pagination.page,
                per_page: pagination.perPage,
                ...(revealed ? {} : { reveal: 'true' }),
            },
            { preserveState: true, preserveScroll: true, replace: true },
        );
    };

    useEffect(() => {
        if (search === filters.search) {
            return;
        }
        const timer = window.setTimeout(() => {
            navigate({ search, page: 1 });
        }, 260);
        return () => window.clearTimeout(timer);
    }, [search]);

    const toggleSort = (column: string) => {
        const nextSort = filters.sort === column ? `-${column}` : column;
        navigate({ sort: nextSort, page: 1 });
    };

    const resourceTitle = formatResourceName(resource.name);

    return (
        <ConsoleLayout
            title={`${resourceTitle} records`}
            breadcrumbs={[
                { label: 'Resources', href: '/console/resources' },
                { label: resourceTitle, href: `/console/resources/${encodeURIComponent(resource.name)}/records` },
                { label: 'Records' },
            ]}
            topBarActions={
                capabilities.canCreate && (
                    <Link
                        href={`/console/resources/${encodeURIComponent(resource.name)}/records/create`}
                        className="focus-ring inline-flex h-8 items-center gap-1.5 rounded-[8px] bg-foreground px-3 text-[13px] font-medium text-ink transition-colors hover:bg-[var(--btn-primary-hover)]"
                    >
                        <PlusIcon className="size-3.5" />
                        New record
                    </Link>
                )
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
                subtitle={
                    canEditRecords
                        ? 'Browse, search, and edit live records using your active role permissions.'
                        : 'Browse and search live records using your active role permissions.'
                }
            />

            <div className="mt-5 flex flex-wrap items-center justify-between gap-3">
                <SegmentedControl>
                    <SegmentedTab
                        label="Records"
                        count={resource.recordCount}
                        active
                        href={`/console/resources/${encodeURIComponent(resource.name)}/records`}
                    />
                    <SegmentedTab
                        label="Schema"
                        count={resource.fieldCount}
                        active={false}
                        href={`/console/resources/${encodeURIComponent(resource.name)}`}
                    />
                    <SegmentedTab
                        label="Settings"
                        active={false}
                        href={`/console/resources/${encodeURIComponent(resource.name)}/settings`}
                    />
                </SegmentedControl>

                <div className="flex w-full flex-wrap items-center justify-end gap-2 sm:w-auto">
                    {revealAllowed && (
                        <ConsoleButton variant="secondary" size="sm" onClick={toggleReveal}>
                            {revealed ? 'Hide secrets' : 'Reveal secrets'}
                        </ConsoleButton>
                    )}
                    <FilterInput
                        value={search}
                        onChange={setSearch}
                        placeholder="Search records..."
                        className="w-full sm:w-64"
                    />
                </div>
            </div>

            {queryError && (
                <div className="mt-4 rounded-[10px] border border-danger/35 bg-danger/10 px-4 py-2.5 text-[13px] text-danger">
                    {queryError}
                </div>
            )}

            <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                {readDenied ? (
                    <div className="px-6 py-14 text-center">
                        <p className="text-[14px] font-medium text-foreground">No read permission for your roles</p>
                        <p className="mt-1 max-w-md mx-auto text-[13px] text-muted">
                            Record browsing enforces your active role grants. Grant read access on{' '}
                            <span className="font-mono">{resource.name}</span> to inspect records here.
                        </p>
                        <div className="mt-4">
                            <Link
                                href="/console/permissions"
                                className="focus-ring inline-flex h-8 items-center rounded-[8px] bg-foreground px-3 text-[13px] font-medium text-ink"
                            >
                                Open Roles &amp; Permissions
                            </Link>
                        </div>
                    </div>
                ) : records.length === 0 ? (
                    <div className="px-6 py-14 text-center">
                        <p className="text-[14px] font-medium text-foreground">No records found</p>
                        <p className="mt-1 text-[13px] text-muted">
                            {hasSearch
                                ? 'No records matched your search filter.'
                                : resourceHasRecords
                                  ? 'No records on this page.'
                                  : `Create your first record in ${resource.name} to see it here.`}
                        </p>
                        {capabilities.canCreate && !hasSearch && !resourceHasRecords && (
                            <div className="mt-4">
                                <Link
                                    href={`/console/resources/${encodeURIComponent(resource.name)}/records/create`}
                                    className="focus-ring inline-flex h-8 items-center gap-1.5 rounded-[8px] bg-foreground px-3 text-[13px] font-medium text-ink"
                                >
                                    <PlusIcon className="size-3.5" />
                                    New record
                                </Link>
                            </div>
                        )}
                    </div>
                ) : (
                    <>
                        <div className="overflow-x-auto">
                            <table className="w-full border-collapse text-left text-[13.5px]">
                                <thead>
                                    <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                        <th className="py-2.5 pl-4 pr-3 font-medium">ID</th>
                                        {visibleColumns.map((column) => (
                                            <th key={column.name} className="py-2.5 pr-3 font-medium">
                                                {column.sortable && !column.sensitive ? (
                                                    <button
                                                        type="button"
                                                        onClick={() => toggleSort(column.name)}
                                                        className="inline-flex items-center gap-1 hover:text-foreground"
                                                    >
                                                        <span>{column.displayName || column.name}</span>
                                                        {filters.sort === column.name && <span>↑</span>}
                                                        {filters.sort === `-${column.name}` && <span>↓</span>}
                                                    </button>
                                                ) : (
                                                    <span>{column.displayName || column.name}</span>
                                                )}
                                            </th>
                                        ))}
                                        <th className="py-2.5 pr-4 text-right font-medium">
                                            <button
                                                type="button"
                                                onClick={() => toggleSort('updated_at')}
                                                className="inline-flex items-center gap-1 hover:text-foreground"
                                            >
                                                <span>Updated</span>
                                                {filters.sort === 'updated_at' && <span>↑</span>}
                                                {filters.sort === '-updated_at' && <span>↓</span>}
                                            </button>
                                        </th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {records.map((record) => (
                                        <tr
                                            key={record.id}
                                            onClick={() =>
                                                router.visit(
                                                    `/console/resources/${encodeURIComponent(resource.name)}/records/${record.id}${revealed ? '?reveal=true' : ''}`,
                                                )
                                            }
                                            className="cursor-pointer border-b border-line last:border-b-0 transition-colors hover:bg-surface-subtle/70"
                                        >
                                            <td className="py-3 pl-4 pr-3 whitespace-nowrap font-mono text-[12px] text-muted">
                                                {record.id.slice(0, 8)}
                                            </td>
                                            {visibleColumns.map((column) => {
                                                const rawValue = record.attributes[column.name];
                                                return (
                                                    <td key={column.name} className="py-3 pr-3 text-foreground">
                                                        {column.fieldType === 'enum' && typeof rawValue === 'string' ? (
                                                            <StatusPill
                                                                label={rawValue}
                                                                tone={
                                                                    rawValue === 'published' ? 'published' : 'neutral'
                                                                }
                                                                dot={rawValue === 'published'}
                                                            />
                                                        ) : (
                                                            <span className="line-clamp-1">
                                                                {summarizeCell(rawValue)}
                                                            </span>
                                                        )}
                                                    </td>
                                                );
                                            })}
                                            <td className="py-3 pr-4 text-right whitespace-nowrap font-mono text-[12px] text-faint">
                                                {typeof record.attributes.updated_at === 'string'
                                                    ? record.attributes.updated_at.slice(0, 10)
                                                    : '—'}
                                            </td>
                                        </tr>
                                    ))}
                                </tbody>
                            </table>
                        </div>

                        <PaginationFooter
                            page={pagination.page}
                            perPage={pagination.perPage}
                            total={pagination.total}
                            lastPage={pagination.lastPage}
                            noun="records"
                            onPageChange={(nextPage) => navigate({ page: nextPage })}
                            onPerPageChange={(nextPerPage) => navigate({ per_page: nextPerPage, page: 1 })}
                        />
                    </>
                )}
            </div>
        </ConsoleLayout>
    );
}
