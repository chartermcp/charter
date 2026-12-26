import { Link, useForm } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { FilterInput } from '../../../components/console/FilterInput';
import { PageHeader } from '../../../components/console/PageHeader';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { StatusPill } from '../../../components/console/StatusPill';
import { formatResourceName } from '../../../components/console/format';
import { PlusIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { ResourceDetailDto } from '../../../types/console';

interface Props {
    resources: ResourceDetailDto[];
}

export default function ResourcesIndex({ resources }: Props) {
    const [search, setSearch] = useState('');
    const [drawerOpen, setDrawerOpen] = useState(false);
    const form = useForm({
        name: '',
        description: '',
        enabled: true,
        read_only: false,
        allow_anonymous_access: false,
    });

    const filtered = useMemo(() => {
        const query = search.trim().toLowerCase();
        if (!query) {
            return resources;
        }
        return resources.filter(
            (resource) =>
                resource.name.toLowerCase().includes(query) ||
                (resource.description && resource.description.toLowerCase().includes(query)),
        );
    }, [resources, search]);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.post('/console/resources', {
            onSuccess: () => {
                setDrawerOpen(false);
                form.reset();
            },
        });
    };

    return (
        <ConsoleLayout
            title="Resources"
            breadcrumbs={[{ label: 'Resources' }]}
            topBarActions={
                <ConsoleButton variant="primary" size="sm" onClick={() => setDrawerOpen(true)}>
                    <PlusIcon className="size-3.5" />
                    New resource
                </ConsoleButton>
            }
        >
            <PageHeader title="Resources" subtitle="Resources define your API collections, tables, and schemas." />

            <div className="mt-6">
                <FilterInput value={search} onChange={setSearch} placeholder="Filter resources..." />
            </div>

            <div className="mt-4 overflow-hidden rounded-[14px] border border-line bg-surface">
                {filtered.length === 0 ? (
                    <p className="px-4 py-10 text-center text-[13.5px] text-muted">No resources match that filter.</p>
                ) : (
                    <ul className="divide-y divide-line">
                        {filtered.map((resource) => (
                            <li key={resource.id}>
                                <Link
                                    href={`/console/resources/${encodeURIComponent(resource.name)}/records`}
                                    className="focus-ring flex items-center justify-between gap-4 px-4 py-3.5 hover:bg-surface-subtle"
                                >
                                    <div className="min-w-0">
                                        <div className="flex flex-wrap items-center gap-2">
                                            <span className="text-[14px] font-medium text-foreground">
                                                {formatResourceName(resource.name)}
                                            </span>
                                            <StatusPill
                                                label={resource.enabled ? 'enabled' : 'disabled'}
                                                tone={resource.enabled ? 'enabled' : 'disabled'}
                                                dot
                                            />
                                            {resource.readOnly && <StatusPill label="Read-only" tone="readonly" />}
                                        </div>
                                        <p className="mt-0.5 truncate font-mono text-[12px] text-muted">
                                            /v1/{resource.name}
                                            {resource.description ? ` · ${resource.description}` : ''}
                                        </p>
                                    </div>
                                    <span className="shrink-0 font-mono text-[12.5px] text-muted">
                                        {resource.recordCount} records
                                    </span>
                                </Link>
                            </li>
                        ))}
                    </ul>
                )}
            </div>

            <SlideOverDrawer
                open={drawerOpen}
                onClose={() => setDrawerOpen(false)}
                title="New resource"
                subtitle="Creates a resource and prepares its data table."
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
                                form="new-resource-form"
                                processing={form.processing}
                            >
                                Create resource
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="new-resource-form" onSubmit={submit} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Name</span>
                        <input
                            type="text"
                            required
                            value={form.data.name}
                            onChange={(event) => form.setData('name', event.target.value)}
                            placeholder="articles"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13.5px] text-foreground placeholder:text-faint"
                        />
                        {form.errors.name && <span className="block text-[12px] text-danger">{form.errors.name}</span>}
                    </label>
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Description</span>
                        <textarea
                            rows={3}
                            value={form.data.description}
                            onChange={(event) => form.setData('description', event.target.value)}
                            className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3 py-2 text-[13.5px] text-foreground placeholder:text-faint"
                        />
                    </label>
                </form>
            </SlideOverDrawer>
        </ConsoleLayout>
    );
}
