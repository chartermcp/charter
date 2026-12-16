import { Form, Link, usePage } from '@inertiajs/react';

import { Brand, Field, Panel, PrimaryButton, Shell, StatusBanner } from '../../components/ui';

interface Props {
    authMode: 'password' | 'sso';
    allowSignup: boolean;
    ssoProviders: string[];
}

export default function Login({ authMode, allowSignup, ssoProviders }: Props) {
    const { name, status } = usePage().props as { name?: string; status?: string };

    return (
        <Shell>
            <Brand title={name ?? 'Charter'} />

            {status && <StatusBanner>{status}</StatusBanner>}

            <Panel>
                {authMode === 'password' ? (
                    <Form action="/login" method="post" className="space-y-5">
                        {({ errors, processing }) => (
                            <>
                                <Field label="Email" name="email" type="email" required autoComplete="email" error={errors.email} />
                                <Field
                                    label="Password"
                                    name="password"
                                    type="password"
                                    required
                                    autoComplete="current-password"
                                    error={errors.password}
                                />
                                <label className="flex items-center gap-2 text-sm text-muted">
                                    <input
                                        type="checkbox"
                                        name="remember"
                                        value="true"
                                        className="size-4 rounded border-line accent-[var(--accent)]"
                                    />
                                    Remember me
                                </label>
                                <PrimaryButton type="submit" disabled={processing}>
                                    Sign in
                                </PrimaryButton>
                                {allowSignup && (
                                    <p className="text-center text-sm text-muted">
                                        No account?{' '}
                                        <Link
                                            href="/register"
                                            className="text-foreground underline decoration-line-strong underline-offset-4 hover:decoration-foreground"
                                        >
                                            Sign up
                                        </Link>
                                    </p>
                                )}
                            </>
                        )}
                    </Form>
                ) : (
                    <div className="space-y-3">
                        {ssoProviders.length === 0 ? (
                            <p className="text-center text-sm leading-relaxed text-muted">
                                No SSO providers are configured. Set provider client id and secret in the environment.
                            </p>
                        ) : (
                            ssoProviders.map((provider) => (
                                <a
                                    key={provider}
                                    href={`/auth/${provider}/redirect`}
                                    className="inline-flex w-full items-center justify-center rounded-[10px] border border-line bg-surface px-4 py-2.5 text-[15px] font-medium text-foreground transition-colors hover:bg-bg"
                                >
                                    Continue with {provider.charAt(0).toUpperCase() + provider.slice(1)}
                                </a>
                            ))
                        )}
                    </div>
                )}
            </Panel>
        </Shell>
    );
}
