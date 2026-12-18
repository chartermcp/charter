import { Form, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { BrandMark, Field, Panel, PrimaryButton, Scenic, StatusBanner } from '../../components/ui';

interface AccountUser {
    id: string;
    name: string;
    email: string;
    provider: string | null;
    hasPassword: boolean;
    roles: string[];
}

interface AccountToken {
    id: string;
    name: string;
    status: 'active' | 'expired';
    expires_at: string;
    created_at: string;
}

interface Props {
    user: AccountUser;
    authMode: 'password' | 'sso';
    allowSignup: boolean;
    issuedToken: string | null;
    tokens: AccountToken[];
}

export default function Show({ user, authMode, issuedToken, tokens }: Props) {
    const { status } = usePage().props as { status?: string };
    const [copied, setCopied] = useState(false);

    return (
        <Scenic className="px-4 py-10">
            <div className="mx-auto w-full max-w-xl space-y-6">
                <header className="flex items-center justify-between gap-4">
                    <BrandMark className="size-9" />
                    <button
                        type="button"
                        onClick={() => router.post('/logout')}
                        className="text-sm text-muted underline decoration-line-strong underline-offset-4 [text-shadow:0_0_12px_var(--bg),0_1px_2px_var(--bg)] hover:text-foreground hover:decoration-foreground"
                    >
                        Sign out
                    </button>
                </header>

                {status && <StatusBanner>{status}</StatusBanner>}

                {issuedToken && (
                    <div className="space-y-3 rounded-[14px] border border-accent/30 bg-[color-mix(in_srgb,var(--accent)_8%,var(--surface))] p-5">
                        <p className="text-sm font-medium text-accent-text">New access token</p>
                        <code className="block break-all font-mono text-xs leading-relaxed text-soft">
                            {issuedToken}
                        </code>
                        <button
                            type="button"
                            className="text-sm font-medium text-accent-text underline decoration-accent/40 underline-offset-4 hover:decoration-accent"
                            onClick={async () => {
                                await navigator.clipboard.writeText(issuedToken);
                                setCopied(true);
                            }}
                        >
                            {copied ? 'Copied' : 'Copy to clipboard'}
                        </button>
                    </div>
                )}

                <Panel className="space-y-4">
                    <h2 className="text-sm font-semibold text-foreground">Profile</h2>
                    <Form action="/account" method="patch" className="space-y-4">
                        {({ errors, processing }) => (
                            <>
                                <Field label="Name" name="name" defaultValue={user.name} error={errors.name} />
                                <Field
                                    label="Email"
                                    name="email"
                                    type="email"
                                    defaultValue={user.email}
                                    error={errors.email}
                                />
                                <p className="font-mono text-xs text-faint">
                                    Roles: {user.roles.length > 0 ? user.roles.join(', ') : 'none'}
                                    {user.provider ? ` · Linked via ${user.provider}` : ''}
                                </p>
                                <PrimaryButton type="submit" disabled={processing} className="w-auto px-5">
                                    Save profile
                                </PrimaryButton>
                            </>
                        )}
                    </Form>
                </Panel>

                {authMode === 'password' && user.hasPassword && (
                    <Panel className="space-y-4">
                        <h2 className="text-sm font-semibold text-foreground">Change password</h2>
                        <Form action="/account/password" method="put" className="space-y-4">
                            {({ errors, processing }) => (
                                <>
                                    <Field
                                        label="Current password"
                                        name="current_password"
                                        type="password"
                                        autoComplete="current-password"
                                        error={errors.current_password}
                                    />
                                    <Field
                                        label="New password"
                                        name="password"
                                        type="password"
                                        autoComplete="new-password"
                                        error={errors.password}
                                    />
                                    <PrimaryButton type="submit" disabled={processing} className="w-auto px-5">
                                        Update password
                                    </PrimaryButton>
                                </>
                            )}
                        </Form>
                    </Panel>
                )}

                <Panel className="space-y-5">
                    <div>
                        <h2 className="text-sm font-semibold text-foreground">API tokens</h2>
                        <p className="mt-1 text-sm text-muted">
                            Create a Bearer token for `/v1` and `/mcp`. The secret is shown once when you create it.
                        </p>
                    </div>

                    <Form action="/account/tokens" method="post" className="space-y-4 border-b border-line pb-5">
                        {({ errors, processing }) => (
                            <>
                                <Field label="Token name" name="name" defaultValue="api" error={errors.name} />
                                <PrimaryButton type="submit" disabled={processing} className="w-auto px-5">
                                    Create token
                                </PrimaryButton>
                            </>
                        )}
                    </Form>

                    {tokens.length === 0 ? (
                        <p className="text-sm text-muted">No active tokens yet.</p>
                    ) : (
                        <ul className="divide-y divide-line">
                            {tokens.map((token) => (
                                <li
                                    key={token.id}
                                    className="flex items-start justify-between gap-4 py-4 first:pt-0 last:pb-0"
                                >
                                    <div className="min-w-0 space-y-1">
                                        <div className="flex flex-wrap items-center gap-2">
                                            <p className="truncate text-sm font-medium text-foreground">{token.name}</p>
                                            <StatusPill status={token.status} />
                                        </div>
                                        <p className="font-mono text-xs text-faint">
                                            Created {token.created_at}
                                            <span className="mx-1.5 text-line-strong">·</span>
                                            Expires {token.expires_at}
                                        </p>
                                        <p className="truncate font-mono text-[11px] text-faint">{token.id}</p>
                                    </div>
                                    {token.status === 'active' && (
                                        <Form action={`/account/tokens/${token.id}`} method="delete">
                                            {({ processing }) => (
                                                <button
                                                    type="submit"
                                                    disabled={processing}
                                                    className="shrink-0 text-sm font-medium text-danger underline decoration-danger/30 underline-offset-4 hover:decoration-danger disabled:opacity-50"
                                                    onClick={(event) => {
                                                        if (
                                                            !confirm(
                                                                `Revoke token “${token.name}”? Clients using it will stop working immediately.`,
                                                            )
                                                        ) {
                                                            event.preventDefault();
                                                        }
                                                    }}
                                                >
                                                    Revoke
                                                </button>
                                            )}
                                        </Form>
                                    )}
                                </li>
                            ))}
                        </ul>
                    )}
                </Panel>
            </div>
        </Scenic>
    );
}

function StatusPill({ status }: { status: AccountToken['status'] }) {
    const styles =
        status === 'active'
            ? 'bg-[color-mix(in_srgb,var(--accent)_12%,transparent)] text-accent-text'
            : 'bg-bg text-faint';

    return (
        <span className={`rounded-full px-2 py-0.5 text-[11px] font-medium tracking-wide uppercase ${styles}`}>
            {status}
        </span>
    );
}
