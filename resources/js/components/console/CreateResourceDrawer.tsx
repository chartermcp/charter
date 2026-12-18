import { useForm } from '@inertiajs/react';
import type { FormEvent } from 'react';

import { ConsoleButton } from './ConsoleButton';
import { SlideOverDrawer } from './SlideOverDrawer';

interface Props {
    open: boolean;
    onClose: () => void;
    formId?: string;
}

export function CreateResourceDrawer({ open, onClose, formId = 'dashboard-new-resource-form' }: Props) {
    const form = useForm({
        name: '',
        description: '',
        enabled: true,
        read_only: false,
        allow_anonymous_access: false,
    });

    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/console/resources', {
            onSuccess: () => {
                onClose();
                form.reset();
            },
        });
    };

    return (
        <SlideOverDrawer
            open={open}
            onClose={onClose}
            title="New resource"
            subtitle="Creates a resource and prepares its data table."
            footer={
                <>
                    <span />
                    <div className="flex items-center gap-2">
                        <ConsoleButton variant="secondary" size="sm" onClick={onClose}>
                            Cancel
                        </ConsoleButton>
                        <ConsoleButton
                            variant="primary"
                            size="sm"
                            type="submit"
                            form={formId}
                            processing={form.processing}
                        >
                            Create resource
                        </ConsoleButton>
                    </div>
                </>
            }
        >
            <form id={formId} onSubmit={submit} className="space-y-4">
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
    );
}
