import { router, useForm } from '@inertiajs/react';
import { Fragment, useEffect, useId, useRef, useState } from 'react';

import { ConfirmDialog } from '../console/ConfirmDialog';
import { ConsoleButton } from '../console/ConsoleButton';
import { SegmentedControl } from '../console/SegmentedControl';
import { SegmentedTab } from '../console/SegmentedTab';
import { StatusPill, type StatusTone } from '../console/StatusPill';
import { PlusIcon } from '../console/icons';
import { Select } from './Select';
import type { AssistantKey, AssistantProvider } from './types';

interface Props {
    title: string;
    description: string;
    keys: AssistantKey[];
    providers: AssistantProvider[];
    baseUrl: string;
    /** Open the new key form on arrival and move the reader to it. */
    startAdding?: boolean;
    envOverride?: boolean;
    emptyMessage: string;
}

type KeyTab = 'active' | 'inactive';

interface KeyFormData {
    name: string;
    provider: string;
    key: string;
    enabled: boolean;
    is_default: boolean;
}

const fieldClass =
    'focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground placeholder:text-faint disabled:opacity-60';

// Providers turned off by the deployment are missing from the provider list, but saved keys still name them.
const KNOWN_LABELS: Record<string, string> = {
    anthropic: 'Anthropic',
    openai: 'OpenAI',
    gemini: 'Gemini',
    'laravel-cloud': 'Laravel Cloud',
    xai: 'xAI',
    ollama: 'Ollama',
    eleven: 'ElevenLabs',
    typesafe: 'TypeSafe',
};

export function providerLabel(providers: AssistantProvider[], name: string): string {
    return providers.find((provider) => provider.name === name)?.label ?? KNOWN_LABELS[name] ?? name;
}

function unavailableText(key: AssistantKey, envOverride: boolean, provider: string): string {
    if (key.providerStatus === 'unsupported') {
        return "Assistant doesn't support this provider. You can only delete this key.";
    }
    if (key.providerStatus === 'disabled') {
        return 'This deployment has turned this provider off. You can only delete this key.';
    }
    if (!key.enabled) {
        return 'This key is disabled. Edit it to turn it back on.';
    }
    if (!envOverride) {
        return "Assistant can't use this key right now. You can still edit or delete it.";
    }
    return key.isDefault
        ? `This deployment uses its own credentials, so Assistant ignores this key. It stays ${key.scope === 'system' ? 'the' : 'your'} ${provider} default if the override is turned off.`
        : 'This deployment uses its own credentials, so Assistant ignores this key. You can still edit or delete it.';
}

function keyStatus(key: AssistantKey): { label: string; tone: StatusTone } {
    if (key.available) {
        return { label: 'active', tone: 'enabled' };
    }
    return key.enabled || key.providerStatus !== 'offered'
        ? { label: 'unavailable', tone: 'warning' }
        : { label: 'disabled', tone: 'disabled' };
}

export function KeyManager({
    title,
    description,
    keys,
    providers,
    baseUrl,
    startAdding = false,
    envOverride = false,
    emptyMessage,
}: Props) {
    const sectionId = useId();
    const [adding, setAdding] = useState(startAdding && providers.length > 0);
    const [editingId, setEditingId] = useState<string | null>(null);
    const [deleteTarget, setDeleteTarget] = useState<AssistantKey | null>(null);
    const [deleting, setDeleting] = useState(false);
    const [chosenTab, setChosenTab] = useState<KeyTab | null>(null);

    const activeKeys = keys.filter((key) => key.available);
    const inactiveKeys = keys.filter((key) => !key.available);
    const tab = chosenTab ?? (activeKeys.length === 0 && inactiveKeys.length > 0 ? 'inactive' : 'active');
    const visibleKeys = tab === 'active' ? activeKeys : inactiveKeys;
    const keyUrl = (key: AssistantKey) => `${baseUrl.replace(/\/+$/, '')}/${encodeURIComponent(key.id)}`;

    const chooseTab = (next: KeyTab) => {
        setChosenTab(next);
        setEditingId(null);
    };

    // Saving can move a key between tabs, so follow it.
    const showSaved = (enabled: boolean) => {
        setAdding(false);
        chooseTab(enabled && !envOverride ? 'active' : 'inactive');
    };

    const confirmDelete = () => {
        if (!deleteTarget) {
            return;
        }
        setDeleting(true);
        router.delete(keyUrl(deleteTarget), {
            preserveScroll: true,
            onFinish: () => {
                setDeleting(false);
                setDeleteTarget(null);
            },
        });
    };

    return (
        <section
            aria-labelledby={`${sectionId}-title`}
            className="overflow-hidden rounded-[12px] border border-line bg-surface shadow-[0_1px_3px_rgba(24,18,31,0.04)]"
        >
            <div className="flex flex-wrap items-center justify-between gap-4 px-5 py-[18px] sm:px-[22px]">
                <div className="min-w-0 space-y-1">
                    <h2
                        id={`${sectionId}-title`}
                        className="text-[11px] font-semibold tracking-[0.08em] text-faint uppercase"
                    >
                        {title}
                    </h2>
                    <p className="text-[13px] text-muted">{description}</p>
                </div>
                <div className="flex flex-wrap items-center gap-3">
                    <SegmentedControl>
                        <SegmentedTab
                            label="Active"
                            count={activeKeys.length}
                            active={tab === 'active'}
                            onClick={() => chooseTab('active')}
                        />
                        <SegmentedTab
                            label="Inactive"
                            count={inactiveKeys.length}
                            active={tab === 'inactive'}
                            onClick={() => chooseTab('inactive')}
                        />
                    </SegmentedControl>
                    <ConsoleButton
                        variant="primary"
                        size="sm"
                        onClick={() => {
                            setAdding((open) => !open);
                            setEditingId(null);
                        }}
                        disabled={providers.length === 0}
                        aria-expanded={adding}
                        aria-controls={`${sectionId}-add`}
                    >
                        <PlusIcon className="size-3.5" />
                        Add key
                    </ConsoleButton>
                </div>
            </div>

            {providers.length === 0 && (
                <p className="border-t border-line bg-warning/10 px-5 py-2.5 text-[12.5px] text-foreground sm:px-[22px]">
                    No providers are available for new keys.
                </p>
            )}

            {adding && (
                <div
                    id={`${sectionId}-add`}
                    className="border-t border-line bg-surface-subtle/60 px-5 py-4 sm:px-[22px]"
                >
                    <KeyForm
                        providers={providers}
                        action={baseUrl}
                        method="post"
                        envOverride={envOverride}
                        submitLabel="Save key"
                        focusOnMount={startAdding}
                        onCancel={() => setAdding(false)}
                        onSuccess={showSaved}
                    />
                </div>
            )}

            {visibleKeys.length === 0 ? (
                <p className="border-t border-line px-5 py-10 text-center text-[13px] text-muted sm:px-[22px]">
                    {keys.length === 0 ? emptyMessage : tab === 'active' ? 'No active keys.' : 'No inactive keys.'}
                </p>
            ) : (
                <div className="overflow-x-auto border-t border-line">
                    <table className="w-full min-w-[640px] border-collapse text-left text-[13px]">
                        <thead>
                            <tr className="border-b border-line bg-surface-subtle text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">
                                <th className="py-2.5 pr-3 pl-5 font-semibold sm:pl-[22px]">Key</th>
                                <th className="w-[116px] py-2.5 pr-3 font-semibold">Provider</th>
                                <th className="w-[120px] py-2.5 pr-3 font-semibold">Status</th>
                                <th className="w-[116px] py-2.5 pr-3 font-semibold">Created</th>
                                <th className="w-[160px] py-2.5 pr-5 text-right font-semibold sm:pr-[22px]">Action</th>
                            </tr>
                        </thead>
                        <tbody>
                            {visibleKeys.map((key) => {
                                const provider = providerLabel(providers, key.provider);
                                const status = keyStatus(key);
                                const editing = editingId === key.id;
                                return (
                                    <Fragment key={key.id}>
                                        <tr className="border-b border-line last:border-b-0">
                                            <td className="py-3 pr-3 pl-5 sm:pl-[22px]">
                                                <div className="flex flex-wrap items-center gap-2">
                                                    <p className="text-[13.5px] font-medium break-words text-foreground">
                                                        {key.name}
                                                    </p>
                                                    {key.isDefault && key.available && (
                                                        <StatusPill label="default" tone="neutral" />
                                                    )}
                                                </div>
                                                <p className="font-mono text-[11px] text-faint">
                                                    {key.keyPrefix || 'No prefix'}
                                                </p>
                                                {!key.available && (
                                                    <p className="mt-1 text-[12px] text-muted">
                                                        {unavailableText(key, envOverride, provider)}
                                                    </p>
                                                )}
                                            </td>
                                            <td className="py-3 pr-3 whitespace-nowrap text-muted">{provider}</td>
                                            <td className="py-3 pr-3 whitespace-nowrap">
                                                <StatusPill label={status.label} tone={status.tone} dot />
                                            </td>
                                            <td className="py-3 pr-3 font-mono text-[12px] whitespace-nowrap text-muted">
                                                {key.createdAt.slice(0, 10)}
                                            </td>
                                            <td className="py-3 pr-5 whitespace-nowrap sm:pr-[22px]">
                                                <div className="flex justify-end gap-2">
                                                    <ConsoleButton
                                                        size="sm"
                                                        onClick={() => {
                                                            setEditingId(editing ? null : key.id);
                                                            setAdding(false);
                                                        }}
                                                        aria-expanded={editing}
                                                        aria-controls={`${sectionId}-${key.id}`}
                                                        aria-label={`${editing ? 'Close' : 'Edit'} key ${key.name}`}
                                                    >
                                                        {editing ? 'Close' : 'Edit'}
                                                    </ConsoleButton>
                                                    <ConsoleButton
                                                        variant="danger"
                                                        size="sm"
                                                        onClick={() => setDeleteTarget(key)}
                                                        aria-label={`Delete key ${key.name}`}
                                                    >
                                                        Delete
                                                    </ConsoleButton>
                                                </div>
                                            </td>
                                        </tr>
                                        {editing && (
                                            <tr
                                                id={`${sectionId}-${key.id}`}
                                                className="border-b border-line last:border-b-0"
                                            >
                                                <td colSpan={5} className="bg-surface-subtle/60 px-5 py-4 sm:px-[22px]">
                                                    <KeyForm
                                                        providers={providers}
                                                        existing={key}
                                                        action={keyUrl(key)}
                                                        method="patch"
                                                        envOverride={envOverride}
                                                        submitLabel="Save changes"
                                                        onCancel={() => setEditingId(null)}
                                                        onSuccess={showSaved}
                                                    />
                                                </td>
                                            </tr>
                                        )}
                                    </Fragment>
                                );
                            })}
                        </tbody>
                    </table>
                </div>
            )}

            <p className="border-t border-line bg-surface-subtle px-5 py-2.5 text-[12px] text-faint sm:px-[22px]">
                Charter encrypts secrets and never shows them after you save.
            </p>

            <ConfirmDialog
                open={deleteTarget !== null}
                onClose={() => setDeleteTarget(null)}
                onConfirm={confirmDelete}
                title="Delete provider key?"
                targetLabel={deleteTarget?.name ?? ''}
                description="Conversations that use this key switch to another one if you have one available."
                confirmLabel="Delete key"
                processing={deleting}
            />
        </section>
    );
}

function KeyForm({
    providers,
    existing,
    action,
    method,
    submitLabel,
    envOverride,
    focusOnMount = false,
    onCancel,
    onSuccess,
}: {
    providers: AssistantProvider[];
    existing?: AssistantKey;
    action: string;
    method: 'post' | 'patch';
    submitLabel: string;
    envOverride: boolean;
    focusOnMount?: boolean;
    onCancel: () => void;
    onSuccess: (enabled: boolean) => void;
}) {
    const form = useForm<KeyFormData>({
        name: existing?.name ?? '',
        provider: existing?.provider ?? providers[0]?.name ?? '',
        key: '',
        enabled: existing?.enabled ?? true,
        is_default: existing?.isDefault ?? false,
    });

    const keyOptional = form.data.provider === 'ollama';
    const nameRef = useRef<HTMLInputElement>(null);

    useEffect(() => {
        if (focusOnMount) {
            nameRef.current?.form?.scrollIntoView({ block: 'center' });
            nameRef.current?.focus({ preventScroll: true });
        }
    }, [focusOnMount]);

    const formId = `assistant-key-${existing?.id ?? 'new'}-${method}`;
    const currentProviderMissing = existing && !providers.some((provider) => provider.name === existing.provider);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.transform((data) => {
            const payload: Record<string, string | boolean> = {
                name: data.name,
                provider: data.provider,
                enabled: data.enabled,
                is_default: data.is_default,
            };
            if (!existing || data.key.trim() !== '') {
                payload.key = data.key;
            }
            return payload;
        });
        const options = {
            preserveScroll: true,
            onSuccess: () => {
                form.reset('key');
                onSuccess(form.data.enabled);
            },
        };
        if (method === 'post') {
            form.post(action, options);
        } else {
            form.patch(action, options);
        }
    };

    return (
        <form id={formId} onSubmit={submit} className="space-y-4">
            <div className="grid gap-4 sm:grid-cols-2">
                <label className="block space-y-1.5 text-[13px]">
                    <span className="font-medium text-soft">Name</span>
                    <input
                        ref={nameRef}
                        type="text"
                        required
                        value={form.data.name}
                        onChange={(event) => form.setData('name', event.target.value)}
                        placeholder="Prod OpenAI"
                        autoComplete="off"
                        aria-invalid={Boolean(form.errors.name) || undefined}
                        className={fieldClass}
                    />
                    {form.errors.name && <span className="block text-[12px] text-danger">{form.errors.name}</span>}
                </label>

                <label className="block space-y-1.5 text-[13px]">
                    <span className="font-medium text-soft">Provider</span>
                    <Select
                        value={form.data.provider}
                        onChange={(event) => form.setData('provider', event.target.value)}
                        aria-invalid={Boolean(form.errors.provider) || undefined}
                        className="pl-3 text-[13.5px]"
                    >
                        {currentProviderMissing && existing && (
                            <option value={existing.provider}>
                                {providerLabel(providers, existing.provider)} (unavailable)
                            </option>
                        )}
                        {providers.map((provider) => (
                            <option key={provider.name} value={provider.name}>
                                {provider.label}
                            </option>
                        ))}
                    </Select>
                    {form.errors.provider && (
                        <span className="block text-[12px] text-danger">{form.errors.provider}</span>
                    )}
                </label>
            </div>

            <label className="block space-y-1.5 text-[13px]">
                <span className="font-medium text-soft">{existing ? 'Replace secret' : 'API key'}</span>
                <input
                    type="password"
                    required={!existing && !keyOptional}
                    value={form.data.key}
                    onChange={(event) => form.setData('key', event.target.value)}
                    placeholder={
                        existing
                            ? 'Leave blank to keep the saved secret'
                            : keyOptional
                              ? 'Leave blank for a local Ollama server'
                              : 'Paste the provider API key'
                    }
                    autoComplete="new-password"
                    spellCheck={false}
                    aria-invalid={Boolean(form.errors.key) || undefined}
                    className={`${fieldClass} font-mono`}
                />
                <span className="block text-[12px] text-faint">
                    {existing
                        ? 'Charter never shows the saved secret. Enter a new one only to replace it.'
                        : 'Charter encrypts the secret and never shows it after you save.'}
                </span>
                {form.errors.key && <span className="block text-[12px] text-danger">{form.errors.key}</span>}
            </label>

            <div className="flex flex-wrap gap-x-6 gap-y-2">
                <label className="flex min-h-8 items-center gap-2 text-[13px] text-foreground">
                    <input
                        type="checkbox"
                        checked={form.data.enabled}
                        onChange={(event) => form.setData('enabled', event.target.checked)}
                        className="size-5 accent-[var(--accent)]"
                    />
                    Enabled
                </label>
                <label className="flex min-h-8 items-center gap-2 text-[13px] text-foreground">
                    <input
                        type="checkbox"
                        checked={form.data.is_default}
                        onChange={(event) => form.setData('is_default', event.target.checked)}
                        className="size-5 accent-[var(--accent)]"
                    />
                    Default for this provider
                </label>
            </div>
            {(form.errors.enabled || form.errors.is_default) && (
                <p className="text-[12px] text-danger">{form.errors.enabled || form.errors.is_default}</p>
            )}

            {envOverride && (
                <p className="rounded-[8px] border border-warning/30 bg-warning/10 px-3 py-2 text-[12.5px] leading-[19px] text-foreground">
                    You can save this key, but Assistant will ignore it while{' '}
                    <code className="font-mono text-[12px]">CHARTER_AI_KEY_OVERRIDE</code> is enabled.
                </p>
            )}

            <div className="flex justify-end gap-2">
                <button
                    type="button"
                    onClick={onCancel}
                    className="focus-ring inline-flex h-8 items-center rounded-[8px] border border-line bg-surface px-3 text-[13px] font-medium text-foreground hover:bg-surface-subtle"
                >
                    Cancel
                </button>
                <button
                    type="submit"
                    disabled={form.processing}
                    className="focus-ring inline-flex h-8 items-center rounded-[8px] bg-foreground px-3 text-[13px] font-medium text-ink hover:bg-[var(--btn-primary-hover)] disabled:opacity-50"
                >
                    {form.processing ? 'Saving…' : submitLabel}
                </button>
            </div>
        </form>
    );
}
