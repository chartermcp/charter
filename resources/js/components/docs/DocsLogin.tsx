import { useState } from 'react';
import { Link, usePage } from '@inertiajs/react';

import type { SharedPageProps } from '../../types/console';
import { firstListableResource } from './docsMeta';
import { clearDocsToken, csrfHeaders, hasSessionHint, maskToken, writeDocsToken } from './token';
import type { DocsAction, DocsNav } from './types';
import { useDocsToken } from './useDocsToken';

const inputClass =
    'focus-ring h-10 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[14px] text-foreground placeholder:text-faint';

export function DocsLogin({ nav, action }: { nav: DocsNav; action: DocsAction }) {
    const stored = useDocsToken();
    const authMode = usePage<SharedPageProps>().props.auth?.authMode ?? 'password';
    const sessionAction = action.id === 'issue-token-from-session' || authMode === 'sso';
    const listable = firstListableResource(nav);
    const listHref = listable?.actions.find((item) => item.id === 'list')?.href ?? '/docs';
    const listLabel = listable ? `List ${listable.label.toLowerCase()}` : 'Open docs';

    return (
        <article className="max-w-[52rem]">
            <h1 className="text-[28px] leading-[34px] font-semibold tracking-[-0.025em] text-foreground">
                Log in to try the API
            </h1>
            <p className="mt-3 max-w-[65ch] text-[15px] leading-6 text-soft">
                {sessionAction
                    ? 'Sign in with SSO. Charter stores the token for Try it on every endpoint. You never paste JSON.'
                    : 'Sign in with email and password. Charter stores the token for Try it on every endpoint. You never paste JSON.'}
            </p>

            <div className="mt-8 grid items-start gap-6 lg:grid-cols-[minmax(0,22rem)_minmax(0,1fr)]">
                {stored ? <SignedInCard /> : sessionAction ? <SessionForm /> : <PasswordForm />}
                {stored && <TokenReadyCard token={stored.token} listHref={listHref} listLabel={listLabel} />}
            </div>
        </article>
    );
}

function PasswordForm() {
    const [email, setEmail] = useState('');
    const [password, setPassword] = useState('');
    const [name, setName] = useState('docs');
    const [error, setError] = useState<string | null>(null);
    const [pending, setPending] = useState(false);

    return (
        <form
            className="space-y-3 rounded-[12px] border border-line bg-surface p-4"
            onSubmit={(event) => {
                event.preventDefault();
                setPending(true);
                setError(null);
                void issuePasswordToken(email, password, name)
                    .catch((caught: unknown) => {
                        setError(caught instanceof Error ? caught.message : 'Could not issue a token.');
                    })
                    .finally(() => setPending(false));
            }}
        >
            <label className="block space-y-1.5">
                <span className="text-[12px] font-semibold tracking-[0.08em] text-muted uppercase">Email</span>
                <input
                    type="email"
                    required
                    value={email}
                    onChange={(event) => setEmail(event.target.value)}
                    className={inputClass}
                    autoComplete="username"
                />
            </label>
            <label className="block space-y-1.5">
                <span className="text-[12px] font-semibold tracking-[0.08em] text-muted uppercase">Password</span>
                <input
                    type="password"
                    required
                    value={password}
                    onChange={(event) => setPassword(event.target.value)}
                    className={inputClass}
                    autoComplete="current-password"
                />
            </label>
            <label className="block space-y-1.5">
                <span className="text-[12px] font-semibold tracking-[0.08em] text-muted uppercase">Token name</span>
                <input required value={name} onChange={(event) => setName(event.target.value)} className={inputClass} />
            </label>
            {error && (
                <p role="alert" className="text-[13px] text-danger">
                    {error}
                </p>
            )}
            <button
                type="submit"
                disabled={pending}
                className="focus-ring inline-flex h-10 w-full items-center justify-center rounded-[9px] bg-foreground text-[14px] font-medium text-ink disabled:opacity-50"
            >
                {pending ? 'Getting token…' : 'Get token'}
            </button>
        </form>
    );
}

function SessionForm() {
    const [name, setName] = useState('docs');
    const [error, setError] = useState<string | null>(null);
    const [pending, setPending] = useState(false);
    const sessionReady = hasSessionHint();

    if (!sessionReady) {
        return (
            <div className="space-y-3 rounded-[12px] border border-line bg-surface p-4">
                <p className="text-[14px] leading-6 text-soft">
                    This server uses single sign-on. Log in, then return here to get a token for Try it.
                </p>
                <a
                    href={`/login?intended=${encodeURIComponent('/docs/authentication/issue-token-from-session')}`}
                    className="focus-ring inline-flex h-10 w-full items-center justify-center rounded-[9px] bg-foreground text-[14px] font-medium text-ink"
                >
                    Log in
                </a>
            </div>
        );
    }

    return (
        <form
            className="space-y-3 rounded-[12px] border border-line bg-surface p-4"
            onSubmit={(event) => {
                event.preventDefault();
                setPending(true);
                setError(null);
                void issueSessionToken(name)
                    .catch((caught: unknown) => {
                        setError(caught instanceof Error ? caught.message : 'Could not issue a token.');
                    })
                    .finally(() => setPending(false));
            }}
        >
            <p className="text-[14px] leading-6 text-soft">You are signed in. Issue a token for Try it.</p>
            <label className="block space-y-1.5">
                <span className="text-[12px] font-semibold tracking-[0.08em] text-muted uppercase">Token name</span>
                <input value={name} onChange={(event) => setName(event.target.value)} className={inputClass} />
            </label>
            {error && (
                <p role="alert" className="text-[13px] text-danger">
                    {error}
                </p>
            )}
            <button
                type="submit"
                disabled={pending}
                className="focus-ring inline-flex h-10 w-full items-center justify-center rounded-[9px] bg-foreground text-[14px] font-medium text-ink disabled:opacity-50"
            >
                {pending ? 'Getting token…' : 'Get token'}
            </button>
        </form>
    );
}

function SignedInCard() {
    const stored = useDocsToken();
    const [pending, setPending] = useState(false);

    return (
        <div className="space-y-3 rounded-[12px] border border-line bg-surface p-4">
            <p className="text-[14px] text-soft">A token is stored for Try it in this browser tab.</p>
            <button
                type="button"
                disabled={pending}
                onClick={() => {
                    setPending(true);
                    void signOut(stored?.token ?? null).finally(() => setPending(false));
                }}
                className="focus-ring inline-flex h-10 items-center rounded-[9px] border border-line px-4 text-[13px] font-medium text-foreground"
            >
                {pending ? 'Signing out…' : 'Sign out'}
            </button>
        </div>
    );
}

function TokenReadyCard({ token, listHref, listLabel }: { token: string; listHref: string; listLabel: string }) {
    const [copied, setCopied] = useState(false);

    return (
        <div className="rounded-[12px] border border-line bg-surface p-4">
            <div className="flex items-center justify-between gap-3">
                <p className="text-[12px] font-semibold tracking-[0.08em] text-muted uppercase">Token ready</p>
                <span className="font-mono text-[12px] text-success">201</span>
            </div>
            <p className="mt-2 text-[13px] leading-5 text-muted">
                Use this token on every Try it request. Charter keeps it until you revoke it.
            </p>
            <div className="mt-3 rounded-[10px] bg-[#16161B] px-3 py-2.5">
                <p className="font-mono text-[11px] text-[#A1A1AA]">Authorization</p>
                <p className="mt-1 font-mono text-[13px] break-all text-[#E4E4E7]">Bearer {maskToken(token)}</p>
            </div>
            <div className="mt-3 flex flex-wrap items-center gap-2">
                <button
                    type="button"
                    onClick={() => {
                        if (!navigator.clipboard) return;
                        void navigator.clipboard.writeText(token).then(() => {
                            setCopied(true);
                            window.setTimeout(() => setCopied(false), 1600);
                        });
                    }}
                    className="focus-ring inline-flex h-9 items-center rounded-[8px] border border-line px-3 text-[13px] font-medium"
                >
                    {copied ? 'Copied' : 'Copy'}
                </button>
                <Link
                    href={listHref}
                    className="focus-ring inline-flex h-9 items-center rounded-[8px] bg-foreground px-3 text-[13px] font-medium text-ink"
                >
                    {listLabel}
                </Link>
            </div>
        </div>
    );
}

async function issuePasswordToken(email: string, password: string, name: string): Promise<void> {
    const response = await fetch('/api/auth/token', {
        method: 'POST',
        headers: { Accept: 'application/json', 'Content-Type': 'application/json' },
        body: JSON.stringify({ email, password, name }),
    });
    const token = await readIssuedToken(response);
    writeDocsToken({ token, name, email });
}

async function issueSessionToken(name: string): Promise<void> {
    const response = await fetch('/api/auth/token/session', {
        method: 'POST',
        credentials: 'include',
        headers: csrfHeaders(),
        body: JSON.stringify({ name }),
    });
    const token = await readIssuedToken(response);
    writeDocsToken({ token, name, email: null });
}

async function readIssuedToken(response: Response): Promise<string> {
    const body = (await response.json().catch(() => null)) as {
        access_token?: string;
        errors?: { detail?: string }[];
    } | null;
    if (!response.ok || !body?.access_token) {
        throw new Error(body?.errors?.[0]?.detail ?? 'Could not issue a token.');
    }
    return body.access_token;
}

async function signOut(token: string | null): Promise<void> {
    if (token) {
        await fetch('/api/auth/token', {
            method: 'DELETE',
            headers: { Authorization: `Bearer ${token}`, Accept: 'application/json' },
        }).catch(() => undefined);
    }
    clearDocsToken();
}
