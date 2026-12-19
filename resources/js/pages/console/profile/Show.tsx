import { Link, router, useForm, usePage } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { RoleBadge } from '../../../components/console/RoleBadge';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { StatusPill } from '../../../components/console/StatusPill';
import { CheckIcon, CopyIcon, PlusIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { SharedPageProps } from '../../../types/console';

interface ProfileDto {
    id: string;
    name: string;
    email: string;
    emailVerified: boolean;
    provider: string | null;
    providerId: string | null;
    hasPassword: boolean;
    roles: string[];
    createdAt: string;
    updatedAt: string;
}

interface ProfileTokenRow {
    id: string;
    name: string;
    status: 'active' | 'expiring' | 'expired';
    isActive: boolean;
    createdAt: string;
    expiresAt: string;
}

interface ProfileActivityRow {
    id: string;
    action: string;
    objectLabel: string;
    source: string;
    summary: string;
    occurredAt: string;
}

interface Props {
    profile: ProfileDto;
    authMode: 'password' | 'sso';
    tokens: ProfileTokenRow[];
    recentActivity: ProfileActivityRow[];
    defaultTtl: number;
}

const TTL_PRESETS = [
    { label: '7 days', seconds: 7 * 86_400 },
    { label: '30 days', seconds: 30 * 86_400 },
    { label: '90 days', seconds: 90 * 86_400 },
    { label: '1 year', seconds: 365 * 86_400 },
];

function initialsOf(name: string): string {
    const parts = name
        .trim()
        .split(/\s+/)
        .filter((part) => part.length > 0);
    if (parts.length === 0) {
        return '?';
    }
    if (parts.length === 1) {
        return parts[0].slice(0, 2).toUpperCase();
    }
    return `${parts[0][0]}${parts[parts.length - 1][0]}`.toUpperCase();
}

function formatProviderName(provider: string): string {
    const lower = provider.toLowerCase();
    if (lower === 'github') return 'GitHub';
    if (lower === 'google') return 'Google';
    if (lower === 'microsoft') return 'Microsoft';
    if (lower === 'okta') return 'Okta';
    return provider.charAt(0).toUpperCase() + provider.slice(1);
}

function formatShortDate(iso: string): string {
    return iso.slice(0, 10);
}

function formatDateTime(iso: string): string {
    return iso.slice(0, 16).replace('T', ' ');
}

export default function ProfileShow({ profile, authMode, tokens, recentActivity, defaultTtl }: Props) {
    const page = usePage<SharedPageProps>();
    const consoleProps = page.props.console;
    const flash = page.flash as { issuedToken?: unknown; issuedTokenName?: unknown } | undefined;
    const issuedToken = typeof flash?.issuedToken === 'string' ? flash.issuedToken : null;
    const issuedTokenName = typeof flash?.issuedTokenName === 'string' ? flash.issuedTokenName : null;

    const [tokenTab, setTokenTab] = useState<'active' | 'expired'>('active');
    const [drawerOpen, setDrawerOpen] = useState(false);
    const [revokeTarget, setRevokeTarget] = useState<ProfileTokenRow | null>(null);
    const [revoking, setRevoking] = useState(false);
    const [copiedKey, setCopiedKey] = useState<string | null>(null);

    const profileForm = useForm({
        name: profile.name,
        email: profile.email,
    });

    const passwordForm = useForm({
        current_password: '',
        password: '',
    });

    const tokenForm = useForm({
        name: '',
        ttl_seconds: defaultTtl,
    });

    const activeTokens = useMemo(() => tokens.filter((token) => token.isActive), [tokens]);
    const expiredTokens = useMemo(() => tokens.filter((token) => !token.isActive), [tokens]);
    const visibleTokens = tokenTab === 'active' ? activeTokens : expiredTokens;

    const canChangePassword = authMode === 'password' && profile.hasPassword;
    const authModeLabel = authMode === 'sso' ? 'sso' : profile.provider ? 'password + sso' : 'password';

    const copyText = (key: string, value: string) => {
        void navigator.clipboard?.writeText(value);
        setCopiedKey(key);
        window.setTimeout(() => {
            setCopiedKey((current) => (current === key ? null : current));
        }, 1800);
    };

    const submitProfile = (event: React.FormEvent) => {
        event.preventDefault();
        profileForm.patch('/console/profile', {
            preserveScroll: true,
        });
    };

    const submitPassword = (event: React.FormEvent) => {
        event.preventDefault();
        passwordForm.put('/console/profile/password', {
            preserveScroll: true,
            onSuccess: () => passwordForm.reset(),
        });
    };

    const submitToken = (event: React.FormEvent) => {
        event.preventDefault();
        tokenForm.post('/console/profile/tokens', {
            preserveScroll: true,
            onSuccess: () => {
                setDrawerOpen(false);
                setTokenTab('active');
                tokenForm.setData('name', '');
            },
        });
    };

    const confirmRevoke = () => {
        if (!revokeTarget) {
            return;
        }
        setRevoking(true);
        router.delete(`/console/profile/tokens/${revokeTarget.id}`, {
            preserveScroll: true,
            onFinish: () => {
                setRevoking(false);
                setRevokeTarget(null);
            },
        });
    };

    const resourceCount = consoleProps?.counts.resources ?? 0;
    const adminRole = consoleProps?.adminRole ?? 'admin';

    const rightRail = (
        <div className="space-y-4">
            {/* Account Metadata */}
            <section className="rounded-[12px] border border-line bg-surface p-4">
                <h2 className="text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">Account Metadata</h2>
                <dl className="mt-3 space-y-2.5 text-[12.5px]">
                    <div className="flex items-center justify-between gap-2">
                        <dt className="text-faint">User ID</dt>
                        <dd className="flex items-center gap-1.5 font-mono text-[12px] text-foreground">
                            <span>
                                {profile.id.slice(0, 8)}…{profile.id.slice(-4)}
                            </span>
                            <button
                                type="button"
                                onClick={() => copyText('rail-id', profile.id)}
                                title="Copy user UUID"
                                aria-label="Copy user UUID"
                                className="focus-ring rounded p-0.5 text-muted hover:text-foreground"
                            >
                                {copiedKey === 'rail-id' ? (
                                    <CheckIcon className="size-3 text-success" />
                                ) : (
                                    <CopyIcon className="size-3" />
                                )}
                            </button>
                        </dd>
                    </div>
                    <div className="flex items-center justify-between gap-2">
                        <dt className="text-faint">Auth Mode</dt>
                        <dd className="font-mono text-[12px] text-foreground">{authModeLabel}</dd>
                    </div>
                    <div className="flex items-center justify-between gap-2">
                        <dt className="text-faint">Email</dt>
                        <dd
                            className={`font-mono text-[12px] font-medium ${
                                profile.emailVerified ? 'text-success' : 'text-warning'
                            }`}
                        >
                            {profile.emailVerified ? 'verified' : 'unverified'}
                        </dd>
                    </div>
                    <div className="flex items-center justify-between gap-2">
                        <dt className="text-faint">Active Tokens</dt>
                        <dd className="font-mono text-[12px] text-foreground">{activeTokens.length} live</dd>
                    </div>
                    <div className="flex items-center justify-between gap-2 border-t border-line pt-2.5">
                        <dt className="text-faint">Joined</dt>
                        <dd className="font-mono text-[12px] text-muted">{formatShortDate(profile.createdAt)}</dd>
                    </div>
                    <div className="flex items-center justify-between gap-2">
                        <dt className="text-faint">Updated</dt>
                        <dd className="font-mono text-[12px] text-muted">{formatShortDate(profile.updatedAt)}</dd>
                    </div>
                </dl>
            </section>

            {/* Roles & Access */}
            <section className="rounded-[12px] border border-line bg-surface p-4">
                <div className="flex items-center justify-between gap-2">
                    <h2 className="text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">
                        Roles &amp; Access
                    </h2>
                    <Link
                        href="/console/permissions"
                        className="text-[12px] font-medium text-muted transition-colors hover:text-foreground"
                    >
                        Manage →
                    </Link>
                </div>

                <div className="mt-3 flex flex-wrap items-center gap-1.5">
                    {profile.roles.length > 0 ? (
                        profile.roles.map((role) => <RoleBadge key={role} role={role} isAdmin={role === adminRole} />)
                    ) : (
                        <span className="font-mono text-[12px] text-faint">none</span>
                    )}
                </div>

                <p className="mt-2.5 text-[12.5px] leading-[18px] text-muted">
                    Signed in with console administrator access — full read/write permissions across{' '}
                    {resourceCount === 1 ? '1 resource' : `all ${resourceCount} resources`}, schema, and RBAC rules.
                </p>
            </section>

            {/* Recent Activity */}
            <section className="rounded-[12px] border border-line bg-surface p-4">
                <div className="flex items-center justify-between gap-2">
                    <h2 className="text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">
                        Recent Activity
                    </h2>
                    <Link
                        href={`/console/ledger?actor=${encodeURIComponent(profile.email)}`}
                        className="text-[12px] font-medium text-muted transition-colors hover:text-foreground"
                    >
                        Ledger →
                    </Link>
                </div>

                {recentActivity.length === 0 ? (
                    <p className="mt-3 text-[12.5px] text-muted">No recorded audit ledger entries yet.</p>
                ) : (
                    <ul className="mt-3 divide-y divide-line">
                        {recentActivity.map((entry) => (
                            <li key={entry.id} className="py-2.5 first:pt-0 last:pb-0">
                                <div className="flex items-center justify-between gap-2">
                                    <span className="truncate font-mono text-[12px] font-medium text-foreground">
                                        {entry.action}
                                    </span>
                                    <span className="shrink-0 rounded-[5px] border border-line bg-surface-subtle px-1.5 py-0.5 font-mono text-[10px] leading-none text-faint">
                                        {entry.source}
                                    </span>
                                </div>
                                <p className="mt-0.5 truncate text-[11.5px] text-faint">
                                    {entry.objectLabel ? `${entry.objectLabel} · ` : ''}
                                    {formatDateTime(entry.occurredAt)}
                                </p>
                            </li>
                        ))}
                    </ul>
                )}
            </section>

            {/* Current Session */}
            <section className="rounded-[12px] border border-line bg-surface p-4">
                <div className="flex items-center justify-between gap-2">
                    <h2 className="text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">
                        Current Session
                    </h2>
                    <span className="inline-flex items-center gap-1.5 font-mono text-[11px] text-success">
                        <span aria-hidden className="size-1.5 rounded-full bg-success" />
                        active
                    </span>
                </div>
                <p className="mt-2.5 text-[12.5px] leading-[18px] text-muted">
                    Console web session authenticated via session cookie. Signing out ends this browser session only.
                </p>
                <ConsoleButton
                    variant="danger"
                    size="sm"
                    className="mt-3 w-full"
                    onClick={() => router.post('/logout')}
                >
                    Sign Out of Console
                </ConsoleButton>
            </section>
        </div>
    );

    return (
        <ConsoleLayout
            title="Profile"
            breadcrumbs={[{ label: 'Account' }, { label: 'Profile' }]}
            topBarActions={
                <ConsoleButton variant="primary" size="sm" onClick={() => setDrawerOpen(true)}>
                    <PlusIcon className="size-3.5" />
                    Issue token
                </ConsoleButton>
            }
            rightRail={rightRail}
        >
            <div className="space-y-5">
                {/* Identity header */}
                <header className="flex items-center gap-4">
                    <span
                        aria-hidden
                        className="inline-flex size-[52px] shrink-0 items-center justify-center rounded-[13px] border border-accent/25 bg-accent/10 text-[18px] font-semibold tracking-[-0.02em] text-accent-text"
                    >
                        {initialsOf(profile.name)}
                    </span>
                    <div className="min-w-0 space-y-1.5">
                        <div className="flex flex-wrap items-center gap-2.5">
                            <h1 className="text-[26px] leading-[30px] font-semibold tracking-[-0.025em] text-foreground">
                                {profile.name}
                            </h1>
                            <StatusPill
                                label={profile.emailVerified ? 'verified' : 'unverified'}
                                tone={profile.emailVerified ? 'enabled' : 'warning'}
                                dot
                            />
                            {profile.roles.map((role) => (
                                <RoleBadge key={role} role={role} isAdmin={role === adminRole} />
                            ))}
                        </div>
                        <div className="flex flex-wrap items-center gap-2 text-[12px]">
                            <span className="font-mono text-muted">{profile.email}</span>
                            <span aria-hidden className="text-line-strong">
                                ·
                            </span>
                            <span className="font-mono text-faint">{profile.id}</span>
                            <span aria-hidden className="text-line-strong">
                                ·
                            </span>
                            <button
                                type="button"
                                onClick={() => copyText('header-id', profile.id)}
                                className="focus-ring inline-flex items-center gap-1 rounded font-medium text-muted transition-colors hover:text-foreground"
                            >
                                {copiedKey === 'header-id' ? (
                                    <>
                                        <CheckIcon className="size-3 text-success" />
                                        Copied
                                    </>
                                ) : (
                                    'Copy ID'
                                )}
                            </button>
                        </div>
                    </div>
                </header>

                {/* Profile card */}
                <form
                    onSubmit={submitProfile}
                    className="overflow-hidden rounded-[12px] border border-line bg-surface shadow-[0_1px_3px_rgba(24,18,31,0.04)]"
                >
                    <div className="space-y-4 p-5 sm:px-[22px]">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                            <h2 className="text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">
                                Profile
                            </h2>
                            <span className="text-[12px] text-faint">
                                Display identity across Console &amp; Audit Ledger
                            </span>
                        </div>

                        <div className="grid gap-4 sm:grid-cols-2">
                            <label className="block space-y-1.5 text-[13px]">
                                <span className="flex items-center justify-between gap-2">
                                    <span className="font-medium text-foreground">Full Name</span>
                                    <span className="font-mono text-[11px] text-faint">required</span>
                                </span>
                                <input
                                    type="text"
                                    required
                                    value={profileForm.data.name}
                                    onChange={(event) => profileForm.setData('name', event.target.value)}
                                    className="focus-ring h-[38px] w-full rounded-[8px] border border-line-strong bg-input-bg px-3 text-[14px] text-foreground placeholder:text-faint"
                                />
                                {profileForm.errors.name && (
                                    <span role="alert" className="block text-[12px] text-danger">
                                        {profileForm.errors.name}
                                    </span>
                                )}
                            </label>

                            <label className="block space-y-1.5 text-[13px]">
                                <span className="flex items-center justify-between gap-2">
                                    <span className="font-medium text-foreground">Email Address</span>
                                    <span
                                        className={`font-mono text-[11px] ${
                                            profile.emailVerified ? 'text-success' : 'text-warning'
                                        }`}
                                    >
                                        {profile.emailVerified ? 'verified' : 'unverified'}
                                    </span>
                                </span>
                                <input
                                    type="email"
                                    required
                                    value={profileForm.data.email}
                                    onChange={(event) => profileForm.setData('email', event.target.value)}
                                    className="focus-ring h-[38px] w-full rounded-[8px] border border-line-strong bg-input-bg px-3 text-[14px] text-foreground placeholder:text-faint"
                                />
                                {profileForm.errors.email && (
                                    <span role="alert" className="block text-[12px] text-danger">
                                        {profileForm.errors.email}
                                    </span>
                                )}
                            </label>
                        </div>
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-3 border-t border-line bg-surface-subtle px-5 py-3 sm:px-[22px]">
                        <span className="text-[12px] text-faint">
                            Changes take effect immediately across Console and API sessions.
                        </span>
                        <div className="flex items-center gap-2">
                            {profileForm.isDirty && (
                                <ConsoleButton
                                    variant="ghost"
                                    size="sm"
                                    type="button"
                                    onClick={() => profileForm.reset()}
                                >
                                    Reset
                                </ConsoleButton>
                            )}
                            <ConsoleButton
                                variant="primary"
                                size="sm"
                                type="submit"
                                processing={profileForm.processing}
                            >
                                Save Profile
                            </ConsoleButton>
                        </div>
                    </div>
                </form>

                {/* Personal API Tokens card */}
                <section className="overflow-hidden rounded-[12px] border border-line bg-surface shadow-[0_1px_3px_rgba(24,18,31,0.04)]">
                    <div className="flex flex-wrap items-center justify-between gap-4 px-5 py-[18px] sm:px-[22px]">
                        <div className="min-w-0 space-y-1">
                            <h2 className="text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">
                                Personal API Tokens
                            </h2>
                            <p className="text-[13px] text-muted">
                                Signed PASETO v4 bearer tokens for <span className="font-mono">/v1</span> and{' '}
                                <span className="font-mono">/mcp</span>. Secrets are shown once on creation.
                            </p>
                        </div>

                        <SegmentedControl>
                            <SegmentedTab
                                label="Active"
                                count={activeTokens.length}
                                active={tokenTab === 'active'}
                                onClick={() => setTokenTab('active')}
                            />
                            <SegmentedTab
                                label="Expired"
                                count={expiredTokens.length}
                                active={tokenTab === 'expired'}
                                onClick={() => setTokenTab('expired')}
                            />
                        </SegmentedControl>
                    </div>

                    {issuedToken && (
                        <div className="space-y-2.5 border-y border-warning/25 bg-warning/[0.06] px-5 py-3.5 sm:px-[22px]">
                            <div className="flex flex-wrap items-center justify-between gap-2">
                                <div className="flex flex-wrap items-center gap-2 text-[13px]">
                                    <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-warning" />
                                    <span className="font-semibold text-foreground">
                                        New token issued{issuedTokenName ? `: ${issuedTokenName}` : ''}
                                    </span>
                                    <span className="text-[12px] text-muted">
                                        — copy now; Charter never stores the plaintext secret.
                                    </span>
                                </div>
                                <ConsoleButton
                                    variant="secondary"
                                    size="sm"
                                    onClick={() => copyText('issued-token', issuedToken)}
                                >
                                    {copiedKey === 'issued-token' ? (
                                        <CheckIcon className="size-3.5 text-success" />
                                    ) : (
                                        <CopyIcon className="size-3.5" />
                                    )}
                                    {copiedKey === 'issued-token' ? 'Copied' : 'Copy Token'}
                                </ConsoleButton>
                            </div>
                            <pre className="overflow-x-auto rounded-[8px] border border-[#2e2638] bg-[#18121f] px-3.5 py-2.5 font-mono text-[12px] text-[#f6f2f9] dark:border-[#2e2e3a] dark:bg-[#0b0b0e] dark:text-[#e4e4e7]">
                                {issuedToken}
                            </pre>
                        </div>
                    )}

                    {visibleTokens.length === 0 ? (
                        <div className="border-t border-line px-5 py-10 text-center text-[13px] text-muted sm:px-[22px]">
                            {tokenTab === 'active'
                                ? 'No active personal tokens yet. Issue a token to authenticate CLI or MCP clients.'
                                : 'No expired personal tokens.'}
                        </div>
                    ) : (
                        <div className="overflow-x-auto border-t border-line">
                            <table className="w-full border-collapse text-left text-[13px]">
                                <thead>
                                    <tr className="border-b border-line bg-surface-subtle text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">
                                        <th className="py-2.5 pr-3 pl-5 font-semibold sm:pl-[22px]">Token</th>
                                        <th className="w-[104px] py-2.5 pr-3 font-semibold">Status</th>
                                        <th className="w-[116px] py-2.5 pr-3 font-semibold">Created</th>
                                        <th className="w-[116px] py-2.5 pr-3 font-semibold">Expires</th>
                                        <th className="w-[96px] py-2.5 pr-5 text-right font-semibold sm:pr-[22px]">
                                            Action
                                        </th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {visibleTokens.map((token) => (
                                        <tr key={token.id} className="border-b border-line last:border-b-0">
                                            <td className="py-3 pr-3 pl-5 sm:pl-[22px]">
                                                <p className="text-[13.5px] font-medium text-foreground">
                                                    {token.name}
                                                </p>
                                                <p className="font-mono text-[11px] text-faint">{token.id}</p>
                                            </td>
                                            <td className="py-3 pr-3 whitespace-nowrap">
                                                <StatusPill
                                                    label={token.status}
                                                    tone={
                                                        token.status === 'active'
                                                            ? 'enabled'
                                                            : token.status === 'expiring'
                                                              ? 'warning'
                                                              : 'disabled'
                                                    }
                                                    dot
                                                />
                                            </td>
                                            <td className="py-3 pr-3 font-mono text-[12px] whitespace-nowrap text-muted">
                                                {formatShortDate(token.createdAt)}
                                            </td>
                                            <td
                                                className={`py-3 pr-3 font-mono text-[12px] whitespace-nowrap ${
                                                    token.status === 'expiring'
                                                        ? 'font-medium text-warning'
                                                        : 'text-muted'
                                                }`}
                                            >
                                                {formatShortDate(token.expiresAt)}
                                            </td>
                                            <td className="py-3 pr-5 text-right whitespace-nowrap sm:pr-[22px]">
                                                {token.isActive ? (
                                                    <ConsoleButton
                                                        variant="danger"
                                                        size="sm"
                                                        onClick={() => setRevokeTarget(token)}
                                                    >
                                                        Revoke
                                                    </ConsoleButton>
                                                ) : (
                                                    <span className="text-[12px] text-faint">—</span>
                                                )}
                                            </td>
                                        </tr>
                                    ))}
                                </tbody>
                            </table>
                        </div>
                    )}

                    <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line bg-surface-subtle px-5 py-2.5 text-[12px] sm:px-[22px]">
                        <span className="text-faint">
                            Personal tokens inherit your active roles
                            {profile.roles.length > 0 ? ` (${profile.roles.join(', ')})` : ''}.
                        </span>
                        <Link
                            href="/console/tokens"
                            className="font-medium text-foreground transition-opacity hover:opacity-80"
                        >
                            All workspace tokens →
                        </Link>
                    </div>
                </section>

                {/* Security & Sign-in card */}
                <section className="overflow-hidden rounded-[12px] border border-line bg-surface shadow-[0_1px_3px_rgba(24,18,31,0.04)]">
                    <div className="space-y-4 p-5 sm:px-[22px]">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                            <h2 className="text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">
                                Security &amp; Sign-in
                            </h2>
                            <span className="font-mono text-[11px] text-faint">mode: {authModeLabel}</span>
                        </div>

                        {canChangePassword ? (
                            <form
                                id="update-password-form"
                                onSubmit={submitPassword}
                                className="grid gap-4 sm:grid-cols-2"
                            >
                                <label className="block space-y-1.5 text-[13px]">
                                    <span className="block font-medium text-foreground">Current Password</span>
                                    <input
                                        type="password"
                                        required
                                        autoComplete="current-password"
                                        value={passwordForm.data.current_password}
                                        onChange={(event) =>
                                            passwordForm.setData('current_password', event.target.value)
                                        }
                                        placeholder="Enter current password"
                                        className="focus-ring h-[38px] w-full rounded-[8px] border border-line-strong bg-input-bg px-3 text-[14px] text-foreground placeholder:text-faint"
                                    />
                                    {passwordForm.errors.current_password && (
                                        <span role="alert" className="block text-[12px] text-danger">
                                            {passwordForm.errors.current_password}
                                        </span>
                                    )}
                                </label>

                                <label className="block space-y-1.5 text-[13px]">
                                    <span className="flex items-center justify-between gap-2">
                                        <span className="font-medium text-foreground">New Password</span>
                                        <span className="font-mono text-[11px] text-faint">min 8 chars</span>
                                    </span>
                                    <input
                                        type="password"
                                        required
                                        autoComplete="new-password"
                                        value={passwordForm.data.password}
                                        onChange={(event) => passwordForm.setData('password', event.target.value)}
                                        placeholder="Enter a new password…"
                                        className="focus-ring h-[38px] w-full rounded-[8px] border border-line-strong bg-input-bg px-3 text-[14px] text-foreground placeholder:text-faint"
                                    />
                                    {passwordForm.errors.password && (
                                        <span role="alert" className="block text-[12px] text-danger">
                                            {passwordForm.errors.password}
                                        </span>
                                    )}
                                </label>
                            </form>
                        ) : (
                            <p className="text-[13px] leading-relaxed text-muted">
                                {authMode === 'sso'
                                    ? 'This workspace uses SSO authentication. Passwords are managed by your identity provider.'
                                    : 'This account does not have a local password configured.'}
                            </p>
                        )}
                    </div>

                    {profile.provider && (
                        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-line px-5 py-3.5 sm:px-[22px]">
                            <div className="flex items-center gap-3">
                                <span
                                    aria-hidden
                                    className="inline-flex size-8 shrink-0 items-center justify-center rounded-[8px] border border-line bg-surface-subtle font-mono text-[12px] font-semibold text-foreground uppercase"
                                >
                                    {profile.provider.slice(0, 2)}
                                </span>
                                <div>
                                    <p className="text-[13.5px] font-medium text-foreground">
                                        {formatProviderName(profile.provider)} SSO
                                    </p>
                                    <p className="font-mono text-[11.5px] text-faint">
                                        {profile.providerId ? `${profile.providerId} · ` : ''}
                                        Linked {formatShortDate(profile.createdAt)}
                                    </p>
                                </div>
                            </div>
                            <StatusPill label="connected" tone="enabled" dot />
                        </div>
                    )}

                    {canChangePassword && (
                        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-line bg-surface-subtle px-5 py-3 sm:px-[22px]">
                            <span className="text-[12px] text-faint">
                                Changing your password keeps existing API tokens active.
                            </span>
                            <ConsoleButton
                                variant="primary"
                                size="sm"
                                type="submit"
                                form="update-password-form"
                                processing={passwordForm.processing}
                            >
                                Update Password
                            </ConsoleButton>
                        </div>
                    )}
                </section>
            </div>

            {/* Issue personal API token drawer */}
            <SlideOverDrawer
                open={drawerOpen}
                onClose={() => setDrawerOpen(false)}
                title="Issue personal API token"
                subtitle="Tokens inherit your active roles and authenticate /v1 and /mcp requests."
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
                                form="issue-personal-token-form"
                                processing={tokenForm.processing}
                            >
                                Issue token
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="issue-personal-token-form" onSubmit={submitToken} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Token name</span>
                        <input
                            type="text"
                            required
                            value={tokenForm.data.name}
                            onChange={(event) => tokenForm.setData('name', event.target.value)}
                            placeholder="local-mcp-cli"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground placeholder:text-faint"
                        />
                        {tokenForm.errors.name && (
                            <span role="alert" className="block text-[12px] text-danger">
                                {tokenForm.errors.name}
                            </span>
                        )}
                    </label>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Lifetime</span>
                        <select
                            value={tokenForm.data.ttl_seconds}
                            onChange={(event) => tokenForm.setData('ttl_seconds', Number(event.target.value))}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                        >
                            {TTL_PRESETS.map((preset) => (
                                <option key={preset.seconds} value={preset.seconds}>
                                    {preset.label}
                                </option>
                            ))}
                            {!TTL_PRESETS.some((preset) => preset.seconds === defaultTtl) && (
                                <option value={defaultTtl}>Default ({defaultTtl}s)</option>
                            )}
                        </select>
                    </label>
                </form>
            </SlideOverDrawer>

            <ConfirmDialog
                open={Boolean(revokeTarget)}
                onClose={() => setRevokeTarget(null)}
                onConfirm={confirmRevoke}
                title="Revoke personal API token?"
                targetLabel={revokeTarget ? revokeTarget.name : ''}
                description="Any API or MCP client using this bearer token will immediately receive 401 Unauthorized."
                confirmLabel="Revoke token"
                processing={revoking}
            />
        </ConsoleLayout>
    );
}
