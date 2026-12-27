import { Link, router, useForm } from '@inertiajs/react';
import { useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { PageHeader } from '../../../components/console/PageHeader';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { StatusPill } from '../../../components/console/StatusPill';
import { WebhookEventPicker, type EventGroup } from '../../../components/console/WebhookEventPicker';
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
}

interface DeliveryRow {
    id: string;
    event: string;
    status: string;
    attempts: number;
    lastStatusCode: number | null;
    lastError: string | null;
    createdAt: string;
}

interface AttemptRow {
    id: string;
    deliveryId: string;
    attempt: number;
    statusCode: number | null;
    error: string | null;
    durationMs: number;
    createdAt: string;
}

interface Props {
    webhook: WebhookRow;
    deliveries: DeliveryRow[];
    attempts: AttemptRow[];
    eventCatalog: EventGroup[];
}

export default function WebhooksShow({ webhook, deliveries, attempts, eventCatalog }: Props) {
    const [drawerOpen, setDrawerOpen] = useState(false);
    const [confirmDelete, setConfirmDelete] = useState(false);
    const [selectedDelivery, setSelectedDelivery] = useState<string | null>(deliveries[0]?.id ?? null);
    const form = useForm({
        name: webhook.name,
        url: webhook.url,
        enabled: webhook.enabled,
        events: webhook.events,
        secret_env: webhook.secretEnv ?? '',
        headers:
            webhook.headers.length > 0
                ? webhook.headers.map((header) => ({ name: header.name, valueEnv: header.valueEnv }))
                : [{ name: '', valueEnv: '' }],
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
        form.patch(`/console/webhooks/${webhook.id}`, {
            preserveScroll: true,
            onSuccess: () => setDrawerOpen(false),
        });
    };

    const selectedAttempts = attempts.filter((attempt) => attempt.deliveryId === selectedDelivery);

    return (
        <ConsoleLayout
            title={webhook.name}
            breadcrumbs={[
                { label: 'System' },
                { label: 'Webhooks', href: '/console/webhooks' },
                { label: webhook.name },
            ]}
            topBarActions={
                <div className="flex items-center gap-2">
                    <ConsoleButton
                        variant="secondary"
                        size="sm"
                        onClick={() => router.post(`/console/webhooks/${webhook.id}/tests`)}
                    >
                        Test ping
                    </ConsoleButton>
                    <ConsoleButton variant="secondary" size="sm" onClick={() => setDrawerOpen(true)}>
                        Edit
                    </ConsoleButton>
                    <ConsoleButton variant="danger" size="sm" onClick={() => setConfirmDelete(true)}>
                        Delete
                    </ConsoleButton>
                </div>
            }
        >
            <PageHeader
                title={webhook.name}
                subtitle={webhook.url}
                badges={
                    <StatusPill
                        label={webhook.enabled ? 'enabled' : 'disabled'}
                        tone={webhook.enabled ? 'enabled' : 'disabled'}
                        dot={webhook.enabled}
                    />
                }
            />

            {webhook.missingEnv.length > 0 && (
                <div className="mt-5 rounded-[12px] border border-warning/40 bg-warning/10 p-4 text-[13px] text-muted">
                    Missing environment variables: {webhook.missingEnv.join(', ')}
                </div>
            )}

            <div className="mt-5 grid gap-4 md:grid-cols-2">
                <div className="rounded-[14px] border border-line bg-surface p-4">
                    <p className="text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">Events</p>
                    <p className="mt-2 font-mono text-[13px] text-foreground">{webhook.events.join(', ')}</p>
                </div>
                <div className="rounded-[14px] border border-line bg-surface p-4">
                    <p className="text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">Signing env</p>
                    <p className="mt-2 font-mono text-[13px] text-foreground">{webhook.signingEnv}</p>
                </div>
            </div>

            {webhook.headers.length > 0 && (
                <div className="mt-5 rounded-[14px] border border-line bg-surface p-4">
                    <p className="text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">Headers</p>
                    <ul className="mt-2 space-y-1 font-mono text-[13px] text-foreground">
                        {webhook.headers.map((header) => (
                            <li key={header.name}>
                                {header.name}: {header.valueEnv}
                            </li>
                        ))}
                    </ul>
                </div>
            )}

            <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                <div className="border-b border-line px-4 py-3 text-[13px] font-medium text-foreground">Deliveries</div>
                {deliveries.length === 0 ? (
                    <div className="px-6 py-10 text-center text-[13.5px] text-muted">No deliveries yet.</div>
                ) : (
                    <table className="w-full border-collapse text-left text-[13.5px]">
                        <thead>
                            <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                <th className="py-2.5 pl-4 pr-3 font-medium">Event</th>
                                <th className="py-2.5 pr-3 font-medium">Status</th>
                                <th className="py-2.5 pr-3 font-medium">Attempts</th>
                                <th className="py-2.5 pr-4 text-right font-medium">Action</th>
                            </tr>
                        </thead>
                        <tbody>
                            {deliveries.map((delivery) => (
                                <tr
                                    key={delivery.id}
                                    className="cursor-pointer border-b border-line last:border-b-0"
                                    onClick={() => setSelectedDelivery(delivery.id)}
                                >
                                    <td className="py-3 pl-4 pr-3">
                                        <p className="font-medium text-foreground">{delivery.event}</p>
                                        <p className="font-mono text-[11.5px] text-faint">{delivery.id}</p>
                                    </td>
                                    <td className="py-3 pr-3">
                                        <StatusPill
                                            label={delivery.status}
                                            tone={
                                                delivery.status === 'succeeded'
                                                    ? 'enabled'
                                                    : delivery.status === 'failed'
                                                      ? 'disabled'
                                                      : 'warning'
                                            }
                                        />
                                    </td>
                                    <td className="py-3 pr-3 text-muted">{delivery.attempts}</td>
                                    <td className="py-3 pr-4 text-right">
                                        {delivery.status !== 'succeeded' && (
                                            <ConsoleButton
                                                variant="secondary"
                                                size="sm"
                                                onClick={(event) => {
                                                    event.stopPropagation();
                                                    router.post(`/console/webhook-deliveries/${delivery.id}/retries`);
                                                }}
                                            >
                                                Retry
                                            </ConsoleButton>
                                        )}
                                    </td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                )}
            </div>

            {selectedDelivery && (
                <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                    <div className="border-b border-line px-4 py-3 text-[13px] font-medium text-foreground">
                        Attempts
                    </div>
                    <table className="w-full border-collapse text-left text-[13.5px]">
                        <thead>
                            <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                <th className="py-2.5 pl-4 pr-3 font-medium">#</th>
                                <th className="py-2.5 pr-3 font-medium">Status</th>
                                <th className="py-2.5 pr-3 font-medium">Duration</th>
                                <th className="py-2.5 pr-4 font-medium">Error</th>
                            </tr>
                        </thead>
                        <tbody>
                            {selectedAttempts.map((attempt) => (
                                <tr key={attempt.id} className="border-b border-line last:border-b-0">
                                    <td className="py-3 pl-4 pr-3">{attempt.attempt}</td>
                                    <td className="py-3 pr-3">{attempt.statusCode ?? '—'}</td>
                                    <td className="py-3 pr-3 text-muted">{attempt.durationMs} ms</td>
                                    <td className="py-3 pr-4 text-muted">{attempt.error ?? '—'}</td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </div>
            )}

            <p className="mt-4 text-[12.5px] text-muted">
                <Link href="/console/webhooks" className="hover:underline">
                    Back to webhooks
                </Link>
            </p>

            <SlideOverDrawer
                open={drawerOpen}
                onClose={() => setDrawerOpen(false)}
                title="Edit webhook"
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
                                form="edit-webhook-form"
                                processing={form.processing}
                            >
                                Save
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="edit-webhook-form" onSubmit={submit} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">URL</span>
                        <input
                            type="url"
                            required
                            value={form.data.url}
                            onChange={(event) => form.setData('url', event.target.value)}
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
                    <label className="flex items-center gap-2 text-[13px] text-soft">
                        <input
                            type="checkbox"
                            checked={form.data.enabled}
                            onChange={(event) => form.setData('enabled', event.target.checked)}
                        />
                        Enabled
                    </label>
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Secret env override</span>
                        <input
                            type="text"
                            value={form.data.secret_env}
                            onChange={(event) => form.setData('secret_env', event.target.value)}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 font-mono text-[13px] text-foreground"
                        />
                    </label>
                    <div className="space-y-2">
                        <div className="flex items-center justify-between">
                            <span className="text-[13px] font-medium text-soft">Headers</span>
                            <ConsoleButton
                                variant="ghost"
                                size="sm"
                                onClick={() =>
                                    form.setData('headers', [...form.data.headers, { name: '', valueEnv: '' }])
                                }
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

            <ConfirmDialog
                open={confirmDelete}
                title="Delete webhook"
                targetLabel={webhook.name}
                description="Charter stops sending to this URL. You cannot restore the webhook from the console."
                confirmLabel="Delete"
                onClose={() => setConfirmDelete(false)}
                onConfirm={() => router.delete(`/console/webhooks/${webhook.id}`)}
            />
        </ConsoleLayout>
    );
}
