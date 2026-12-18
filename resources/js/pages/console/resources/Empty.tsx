import { useForm } from '@inertiajs/react';
import { useState } from 'react';

import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { PageHeader } from '../../../components/console/PageHeader';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { LayersIcon, PlusIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';

export default function ResourcesEmpty() {
    const [drawerOpen, setDrawerOpen] = useState(false);
    const form = useForm({
        name: '',
        description: '',
        enabled: true,
        read_only: false,
        allow_anonymous_access: false,
    });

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

            <div className="mt-6 flex flex-col items-center justify-center rounded-[14px] border border-dashed border-line-strong bg-surface px-6 py-16 text-center">
                <span className="flex size-11 items-center justify-center rounded-[12px] border border-line bg-surface-subtle text-muted">
                    <LayersIcon className="size-5" />
                </span>
                <h2 className="mt-4 text-[16px] font-semibold text-foreground">No resources yet</h2>
                <p className="mt-1 max-w-sm text-[13.5px] leading-relaxed text-muted">
                    Create your first resource to start attaching fields, granting role permissions, and serving records
                    over the REST API.
                </p>
                <div className="mt-5">
                    <ConsoleButton variant="primary" onClick={() => setDrawerOpen(true)}>
                        <PlusIcon className="size-4" />
                        Create first resource
                    </ConsoleButton>
                </div>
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
                            placeholder="Published editorial articles and release notes"
                            className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3 py-2 text-[13.5px] text-foreground placeholder:text-faint"
                        />
                    </label>

                    <div className="space-y-2.5 rounded-[10px] border border-line bg-surface-subtle p-3.5 text-[13px]">
                        <label className="flex items-center justify-between gap-3">
                            <span>
                                <span className="block font-medium text-foreground">Enabled</span>
                                <span className="text-[12px] text-muted">
                                    Serve this resource on /v1/{form.data.name || 'name'}
                                </span>
                            </span>
                            <input
                                type="checkbox"
                                checked={form.data.enabled}
                                onChange={(event) => form.setData('enabled', event.target.checked)}
                                className="size-4 accent-foreground"
                            />
                        </label>
                        <label className="flex items-center justify-between gap-3 border-t border-line pt-2.5">
                            <span>
                                <span className="block font-medium text-foreground">Read-only</span>
                                <span className="text-[12px] text-muted">Block create, update, and delete writes</span>
                            </span>
                            <input
                                type="checkbox"
                                checked={form.data.read_only}
                                onChange={(event) => form.setData('read_only', event.target.checked)}
                                className="size-4 accent-foreground"
                            />
                        </label>
                        <label className="flex items-center justify-between gap-3 border-t border-line pt-2.5">
                            <span>
                                <span className="block font-medium text-foreground">Allow anonymous access</span>
                                <span className="text-[12px] text-muted">
                                    Evaluate anonymous role grants without a bearer token
                                </span>
                            </span>
                            <input
                                type="checkbox"
                                checked={form.data.allow_anonymous_access}
                                onChange={(event) => form.setData('allow_anonymous_access', event.target.checked)}
                                className="size-4 accent-foreground"
                            />
                        </label>
                    </div>
                </form>
            </SlideOverDrawer>
        </ConsoleLayout>
    );
}
