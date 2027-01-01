import { Link, router, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { KeyManager, providerLabel } from '../../../components/assistant/KeyManager';
import type { AssistantSettingsProps } from '../../../components/assistant/types';
import { PageHeader } from '../../../components/console/PageHeader';
import { StatusPill } from '../../../components/console/StatusPill';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { SharedPageProps } from '../../../types/console';

export default function AssistantSettings({
    enabled,
    envDisabled,
    envOverride,
    disabledProviders,
    providers,
    systemKeys,
    personalKeys,
    addPersonalKey,
}: AssistantSettingsProps) {
    const page = usePage<SharedPageProps>();
    const errors = page.props.errors as Record<string, string> | undefined;
    const flashed = (page.flash as { status?: unknown } | undefined)?.status;
    const status = typeof flashed === 'string' ? flashed : page.props.status;
    const [checked, setChecked] = useState(enabled);
    const [saving, setSaving] = useState(false);

    useEffect(() => {
        setChecked(enabled);
    }, [enabled]);

    const toggle = () => {
        if (envDisabled || saving) {
            return;
        }
        const next = !checked;
        setChecked(next);
        setSaving(true);
        router.patch(
            '/console/assistant/settings',
            { enabled: next },
            {
                preserveScroll: true,
                onError: () => setChecked(enabled),
                onFinish: () => setSaving(false),
            },
        );
    };

    const effectiveEnabled = enabled && !envDisabled;

    return (
        <ConsoleLayout
            title="Assistant settings"
            breadcrumbs={[
                { label: 'Charter' },
                { label: 'Assistant', href: '/console/assistant' },
                { label: 'Settings' },
            ]}
            topBarActions={
                <div className="flex items-center gap-2">
                    <Link
                        href="/console/assistant/metrics"
                        className="focus-ring inline-flex h-8 items-center rounded-[8px] border border-line bg-surface px-3 text-[13px] font-medium text-foreground transition-colors hover:border-line-strong hover:bg-surface-subtle"
                    >
                        Metrics
                    </Link>
                    {!envDisabled && (
                        <Link
                            href="/console/assistant"
                            className="focus-ring inline-flex h-8 items-center rounded-[8px] border border-line bg-surface px-3 text-[13px] font-medium text-foreground transition-colors hover:border-line-strong hover:bg-surface-subtle"
                        >
                            Open chat
                        </Link>
                    )}
                </div>
            }
        >
            <PageHeader
                title="Assistant settings"
                subtitle="Turn Assistant on or off, and manage system keys and your personal keys."
            />

            <div className="mt-5 space-y-5">
                {typeof status === 'string' && status !== '' && (
                    <p
                        role="status"
                        className="flex items-center gap-2 rounded-[10px] border border-success/30 bg-success/10 px-4 py-2.5 text-[13.5px] text-foreground"
                    >
                        {status}
                    </p>
                )}

                <section className="overflow-hidden rounded-[14px] border border-line bg-surface">
                    <div className="flex items-center justify-between gap-4 px-5 py-4">
                        <div className="min-w-0">
                            <div className="flex flex-wrap items-center gap-2">
                                <h2 className="text-[14.5px] font-semibold text-foreground">Enable Assistant</h2>
                                <StatusPill
                                    label={effectiveEnabled ? 'Enabled' : 'Disabled'}
                                    tone={effectiveEnabled ? 'enabled' : 'disabled'}
                                    dot={effectiveEnabled}
                                />
                            </div>
                            <p className="mt-0.5 text-[12.5px] text-muted">
                                Turns the Assistant chat on or off for everyone in this deployment.
                            </p>
                        </div>
                        <button
                            type="button"
                            role="switch"
                            aria-checked={envDisabled ? false : checked}
                            aria-label="Enable Assistant"
                            disabled={envDisabled || saving}
                            onClick={toggle}
                            className={`focus-ring relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border transition-colors disabled:cursor-not-allowed disabled:opacity-60 ${
                                !envDisabled && checked
                                    ? 'border-foreground bg-foreground'
                                    : 'border-line-strong bg-surface'
                            }`}
                        >
                            <span
                                className={`inline-block size-[18px] rounded-full transition-transform ${
                                    !envDisabled && checked ? 'translate-x-[22px] bg-ink' : 'translate-x-[2px] bg-muted'
                                }`}
                            />
                        </button>
                    </div>

                    {envDisabled && (
                        <p className="border-t border-line bg-warning/10 px-5 py-2.5 text-[12.5px] text-foreground">
                            Assistant is disabled by <code className="font-mono text-[12px]">CHARTER_DISABLE_AI</code>.
                            You can't change this setting until that variable is turned off.
                        </p>
                    )}

                    {envOverride && (
                        <p className="border-t border-line bg-warning/10 px-5 py-2.5 text-[12.5px] text-foreground">
                            <code className="font-mono text-[12px]">CHARTER_AI_KEY_OVERRIDE</code> is enabled. Assistant
                            uses deployment credentials and ignores saved keys.
                        </p>
                    )}

                    {disabledProviders.length > 0 && (
                        <p className="border-t border-line px-5 py-2.5 text-[12.5px] text-muted">
                            Disabled by <code className="font-mono text-[12px]">CHARTER_AI_DISABLED_PROVIDERS</code>:{' '}
                            <span className="font-mono text-[12px] text-foreground">
                                {disabledProviders.map((provider) => providerLabel(providers, provider)).join(', ')}
                            </span>
                            . You can delete saved keys for these providers, but not use them.
                        </p>
                    )}

                    {errors?.enabled && (
                        <p role="alert" className="border-t border-line px-5 py-2.5 text-[12.5px] text-danger">
                            {errors.enabled}
                        </p>
                    )}
                </section>

                <KeyManager
                    title="System keys"
                    description="Provider keys shared with everyone who has console access."
                    keys={systemKeys}
                    providers={providers}
                    baseUrl="/console/assistant/system-keys"
                    envOverride={envOverride}
                    emptyMessage="No system keys yet. Add one to share it with everyone who has console access."
                />

                <KeyManager
                    title="Your personal keys"
                    description="Only you can use these keys. Assistant uses your default key for a provider ahead of the system key."
                    keys={personalKeys}
                    providers={providers}
                    baseUrl="/console/assistant/keys"
                    startAdding={addPersonalKey}
                    envOverride={envOverride}
                    emptyMessage="You have no personal keys yet."
                />
            </div>
        </ConsoleLayout>
    );
}
