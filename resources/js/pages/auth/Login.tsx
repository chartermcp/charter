import { Form, Head, Link, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { AuthLayout } from '../../layouts/AuthLayout';
import type { SharedPageProps } from '../../types/console';

const CREDENTIALS = 'These credentials do not match our records.';

interface Props {
    authMode: 'password' | 'sso';
    allowSignup: boolean;
    ssoProviders: string[];
}

function ProviderIcon({ provider }: { provider: string }) {
    switch (provider.toLowerCase()) {
        case 'github':
            return (
                <svg viewBox="0 0 16 16" fill="currentColor" aria-hidden className="size-4">
                    <path
                        fillRule="evenodd"
                        d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0 0 16 8c0-4.42-3.58-8-8-8Z"
                    />
                </svg>
            );
        case 'google':
            return (
                <svg viewBox="0 0 18 18" aria-hidden className="size-4">
                    <path
                        fill="#4285F4"
                        d="M17.64 9.2c0-.63-.06-1.25-.16-1.84H9v3.48h4.84a4.14 4.14 0 0 1-1.8 2.71v2.26h2.92a8.78 8.78 0 0 0 2.68-6.61Z"
                    />
                    <path
                        fill="#34A853"
                        d="M9 18c2.43 0 4.47-.8 5.96-2.18l-2.92-2.26c-.8.54-1.84.86-3.04.86-2.34 0-4.33-1.58-5.04-3.71H.96v2.33A9 9 0 0 0 9 18Z"
                    />
                    <path fill="#FBBC05" d="M3.96 10.71a5.4 5.4 0 0 1 0-3.42V4.96H.96a9 9 0 0 0 0 8.08l3-2.33Z" />
                    <path
                        fill="#EA4335"
                        d="M9 3.58c1.32 0 2.5.45 3.44 1.35l2.58-2.58C13.46.89 11.43 0 9 0A9 9 0 0 0 .96 4.96l3 2.33C4.67 5.16 6.66 3.58 9 3.58Z"
                    />
                </svg>
            );
        case 'microsoft':
            return (
                <svg viewBox="0 0 16 16" aria-hidden className="size-4">
                    <rect x="1" y="1" width="6.5" height="6.5" fill="#F25022" />
                    <rect x="8.5" y="1" width="6.5" height="6.5" fill="#7FBA00" />
                    <rect x="1" y="8.5" width="6.5" height="6.5" fill="#00A4EF" />
                    <rect x="8.5" y="8.5" width="6.5" height="6.5" fill="#FFB900" />
                </svg>
            );
        default:
            return null;
    }
}

export default function Login({ authMode, allowSignup, ssoProviders }: Props) {
    const { status } = usePage<SharedPageProps>().props;
    const [showPassword, setShowPassword] = useState(false);

    return (
        <AuthLayout status={status}>
            <Head title="Sign in — Charter" />

            {authMode === 'password' ? (
                <Form action="/login" method="post" className="space-y-4">
                    {({ errors, processing }) => {
                        const credentials = errors.email === CREDENTIALS ? errors.email : undefined;

                        return (
                            <>
                                {credentials && (
                                    <p
                                        role="alert"
                                        className="rounded-[9px] border border-danger/35 bg-danger/10 px-3.5 py-2.5 text-[13px] text-danger"
                                    >
                                        {credentials}
                                    </p>
                                )}

                                <label className="block space-y-1.5 text-[13px]">
                                    <span className="font-medium text-soft">Email</span>
                                    <input
                                        name="email"
                                        type="email"
                                        required
                                        autoComplete="email"
                                        placeholder="you@company.com"
                                        aria-invalid={Boolean(credentials || errors.email) || undefined}
                                        className={`focus-ring h-10 w-full rounded-[9px] border bg-input-bg px-3.5 text-[14px] text-foreground placeholder:text-faint transition-colors ${
                                            credentials || errors.email ? 'border-danger' : 'border-line-strong'
                                        }`}
                                    />
                                    {!credentials && errors.email && (
                                        <span className="block text-[12.5px] text-danger">{errors.email}</span>
                                    )}
                                </label>

                                <div className="space-y-1.5 text-[13px]">
                                    <div className="flex items-center justify-between">
                                        <label htmlFor="login-password" className="font-medium text-soft">
                                            Password
                                        </label>
                                    </div>
                                    <div className="relative">
                                        <input
                                            id="login-password"
                                            name="password"
                                            type={showPassword ? 'text' : 'password'}
                                            required
                                            autoComplete="current-password"
                                            aria-invalid={Boolean(credentials || errors.password) || undefined}
                                            className={`focus-ring h-10 w-full rounded-[9px] border bg-input-bg pr-14 pl-3.5 text-[14px] text-foreground placeholder:text-faint transition-colors ${
                                                credentials || errors.password ? 'border-danger' : 'border-line-strong'
                                            }`}
                                        />
                                        <button
                                            type="button"
                                            onClick={() => setShowPassword((prev) => !prev)}
                                            className="focus-ring absolute right-2 top-1/2 -translate-y-1/2 rounded-[6px] px-2 py-1 text-[12px] font-medium text-muted hover:text-foreground"
                                        >
                                            {showPassword ? 'Hide' : 'Show'}
                                        </button>
                                    </div>
                                    {errors.password && (
                                        <span className="block text-[12.5px] text-danger">{errors.password}</span>
                                    )}
                                </div>

                                <label className="flex items-center gap-2 pt-0.5 text-[13px] text-muted select-none">
                                    <input
                                        type="checkbox"
                                        name="remember"
                                        value="true"
                                        className="size-4 rounded border-line-strong accent-foreground"
                                    />
                                    Remember me
                                </label>

                                <button
                                    type="submit"
                                    disabled={processing}
                                    className="focus-ring mt-1 inline-flex h-10 w-full items-center justify-center rounded-[9px] bg-foreground px-4 text-[14px] font-medium text-ink transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-50"
                                >
                                    {processing ? 'Signing in...' : 'Sign in'}
                                </button>

                                {allowSignup && (
                                    <p className="pt-1 text-center text-[13px] text-muted">
                                        No account?{' '}
                                        <Link
                                            href="/register"
                                            className="font-medium text-foreground underline decoration-line-strong underline-offset-4 hover:decoration-foreground"
                                        >
                                            Sign up
                                        </Link>
                                    </p>
                                )}
                            </>
                        );
                    }}
                </Form>
            ) : (
                <div className="space-y-2.5">
                    {ssoProviders.length === 0 ? (
                        <p className="py-2 text-center text-[13.5px] leading-relaxed text-muted">
                            No SSO providers are configured. Set provider client id and secret in the environment.
                        </p>
                    ) : (
                        ssoProviders.map((provider) => (
                            <a
                                key={provider}
                                href={`/auth/${provider}/redirect`}
                                className="focus-ring inline-flex h-10 w-full items-center justify-center gap-2.5 rounded-[9px] border border-line-strong bg-input-bg px-4 text-[14px] font-medium text-foreground transition-colors hover:bg-surface-subtle"
                            >
                                <ProviderIcon provider={provider} />
                                <span>Continue with {provider.charAt(0).toUpperCase() + provider.slice(1)}</span>
                            </a>
                        ))
                    )}
                </div>
            )}
        </AuthLayout>
    );
}
