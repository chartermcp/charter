import { Link, useForm } from '@inertiajs/react';
import { useState } from 'react';

import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { PageHeader } from '../../../components/console/PageHeader';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { StatusPill } from '../../../components/console/StatusPill';
import { WebhookEventPicker, type EventGroup } from '../../../components/console/WebhookEventPicker';
import { PlusIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';

interface HeaderRow {
    name: string;
    valueEnv: string;
}

interface WebhookRow {
    id: string;
    name: string;
    url: string;
    enabled: boolean;
    events: string[];
    secretEnv: string | null;
    signingEnv: string;
    headers: HeaderRow[];
    missingEnv: string[];
    lastDeliveryStatus: string | null;
    lastDeliveryAt: string | null;
}

interface MissingGroup {
    name: string;
    vars: string[];
}

interface Props {
    webhooks: WebhookRow[];
    missingEnv: MissingGroup[];
    eventCatalog: EventGroup[];
}

const emptyHeader = (): HeaderRow => ({ name: '', valueEnv: '' });

export default function WebhooksIndex({ webhooks, missingEnv, eventCatalog }: Props) {
    const [drawerOpen, setDrawerOpen] = useState(false);
    const form = useForm({
        name: '',
        url: '',
        enabled: true,
        events: ['record.*'] as string[],
        secret_env: '',
        headers: [emptyHeader()],
    });

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({
            ...data,
            secret_env: data.secret_env.trim() || null,
            headers: data.headers
                .filter((header) => header.name.trim() && header.valueEnv.trim())
                .map((header) => ({ name: header.name.trim(), value_env: header.valueEnv.trim() })),
        }));
        form.post('/console/webhooks', {
            preserveScroll: true,
            onSuccess: () => {
                setDrawerOpen(false);
                form.reset();
            },
        });
    };

    return (
        <ConsoleLayout
            title="Webhooks"
            breadcrumbs={[{ label: 'System' }, { label: 'Webhooks' }]}
            topBarActions={
                <ConsoleButton variant="primary" size="sm" onClick={() => setDrawerOpen(true)}>
                    <PlusIcon className="size-3.5" />
                    New webhook
                </ConsoleButton>
            }
        >
            <PageHeader
                title="Webhooks"
                subtitle="Charter POSTs signed JSON when a system event matches a webhook. Header values and signing secrets stay in environment variables."
            />

            {missingEnv.length > 0 && (
                <div className="mt-5 rounded-[12px] border border-warning/40 bg-warning/10 p-4">
                    <p className="text-[13.5px] font-semibold text-foreground">Missing webhook environment variables</p>
                    <ul className="mt-2 space-y-1 text-[12.5px] text-muted">
                        {missingEnv.map((group) => (
                            <li key={group.name}>
                                <span className="font-medium text-foreground">{group.name}</span>:{' '}
                                {group.vars.join(', ')}
                            </li>
                        ))}
                    </ul>
                </div>
            )}

            <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                {webhooks.length === 0 ? (
                    <div className="px-6 py-14 text-center text-[13.5px] text-muted">
                        No webhooks yet. Create one to send signed system events.
                    </div>
                ) : (
                    <div className="overflow-x-auto">
                        <table className="w-full border-collapse text-left text-[13.5px]">
                            <thead>
                                <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                    <th className="py-2.5 pl-4 pr-3 font-medium">Webhook</th>
                                    <th className="py-2.5 pr-3 font-medium">Events</th>
                                    <th className="py-2.5 pr-3 font-medium">Status</th>
                                    <th className="py-2.5 pr-3 font-medium">Last delivery</th>
                                    <th className="py-2.5 pr-4 text-right font-medium">Env</th>
                                </tr>
                            </thead>
                            <tbody>
                                {webhooks.map((webhook) => (
                                    <tr key={webhook.id} className="border-b border-line last:border-b-0">
                                        <td className="py-3 pl-4 pr-3">
                                            <Link
                                                href={`/console/webhooks/${webhook.id}`}
                                                className="font-medium text-foreground hover:underline"
                                            >
                                                {webhook.name}
                                            </Link>
                                            <p className="font-mono text-[11.5px] text-faint">{webhook.url}</p>
                                        </td>
                                        <td className="py-3 pr-3 font-mono text-[12px] text-muted">
                                            {webhook.events.join(', ')}
                                        </td>
                                        <td className="py-3 pr-3">
                                            <StatusPill
                                                label={webhook.enabled ? 'enabled' : 'disabled'}
                                                tone={webhook.enabled ? 'enabled' : 'disabled'}
                                                dot={webhook.enabled}
                                            />
                                        </td>
                                        <td className="py-3 pr-3 text-[12.5px] text-muted">
                                            {webhook.lastDeliveryStatus ?? '—'}
                                        </td>
                                        <td className="py-3 pr-4 text-right text-[12px] text-warning">
                                            {webhook.missingEnv.length > 0 ? webhook.missingEnv.join(', ') : '—'}
                                        </td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}
            </div>

            <SlideOverDrawer
                open={drawerOpen}
                onClose={() => setDrawerOpen(false)}
                title="New webhook"
                subtitle="Type environment variable names for the signing secret and headers. Charter reads the values when it sends."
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
                                form="create-webhook-form"
                                processing={form.processing}
                            >
                                Create webhook
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="create-webhook-form" onSubmit={submit} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Name</span>
                        <input
                            type="text"
                            required
                            value={form.data.name}
                            onChange={(event) => form.setData('name', event.target.value)}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                        />
                        {form.errors.name && <span className="block text-[12px] text-danger">{form.errors.name}</span>}
                    </label>
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">URL</span>
                        <input
                            type="url"
                            required
                            value={form.data.url}
                            onChange={(event) => form.setData('url', event.target.value)}
                            placeholder="https://hooks.example.com/charter"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                        />
                        {form.errors.url && <span className="block text-[12px] text-danger">{form.errors.url}</span>}
                    </label>
                    <WebhookEventPicker
                        catalog={eventCatalog}
                        value={form.data.events}
                        onChange={(events) => form.setData('events', events)}
                        error={form.errors.events}
                    />
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Secret env override</span>
                        <input
                            type="text"
                            value={form.data.secret_env}
                            onChange={(event) => form.setData('secret_env', event.target.value)}
                            placeholder="CHARTER_WEBHOOK_SECRET"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                        />
                    </label>
                    <div className="space-y-2">
                        <div className="flex items-center justify-between">
                            <span className="text-[13px] font-medium text-soft">Headers</span>
                            <ConsoleButton
                                variant="ghost"
                                size="sm"
                                onClick={() => form.setData('headers', [...form.data.headers, emptyHeader()])}
                            >
                                Add header
                            </ConsoleButton>
                        </div>
                        {form.data.headers.map((header, index) => (
                            <div key={index} className="grid grid-cols-2 gap-2">
                                <input
                                    type="text"
                                    value={header.name}
                                    onChange={(event) => {
                                        const headers = [...form.data.headers];
                                        headers[index] = { ...header, name: event.target.value };
                                        form.setData('headers', headers);
                                    }}
                                    placeholder="Authorization"
                                    className="focus-ring h-9 rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13px] text-foreground"
                                />
                                <input
                                    type="text"
                                    value={header.valueEnv}
                                    onChange={(event) => {
                                        const headers = [...form.data.headers];
                                        headers[index] = { ...header, valueEnv: event.target.value };
                                        form.setData('headers', headers);
                                    }}
                                    placeholder="CHARTER_WEBHOOK_NOTIFY_AUTH"
                                    className="focus-ring h-9 rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                                />
                            </div>
                        ))}
                        {form.errors.headers && (
                            <span className="block text-[12px] text-danger">{form.errors.headers}</span>
                        )}
                    </div>
                </form>
            </SlideOverDrawer>
        </ConsoleLayout>
    );
}
