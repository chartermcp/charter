import { Form, Head, Link } from '@inertiajs/react';
import { useState } from 'react';

import { AuthLayout } from '../../layouts/AuthLayout';

export default function Register() {
    const [showPassword, setShowPassword] = useState(false);

    return (
        <AuthLayout>
            <Head title="Sign up — Charter" />

            <Form action="/register" method="post" className="space-y-4">
                {({ errors, processing }) => (
                    <>
                        <label className="block space-y-1.5 text-[13px]">
                            <span className="font-medium text-soft">Name</span>
                            <input
                                name="name"
                                type="text"
                                required
                                autoComplete="name"
                                placeholder="Ada Lovelace"
                                aria-invalid={Boolean(errors.name) || undefined}
                                className={`focus-ring h-10 w-full rounded-[9px] border bg-input-bg px-3.5 text-[14px] text-foreground placeholder:text-faint transition-colors ${
                                    errors.name ? 'border-danger' : 'border-line-strong'
                                }`}
                            />
                            {errors.name && <span className="block text-[12.5px] text-danger">{errors.name}</span>}
                        </label>

                        <label className="block space-y-1.5 text-[13px]">
                            <span className="font-medium text-soft">Email</span>
                            <input
                                name="email"
                                type="email"
                                required
                                autoComplete="email"
                                placeholder="ada@company.com"
                                aria-invalid={Boolean(errors.email) || undefined}
                                className={`focus-ring h-10 w-full rounded-[9px] border bg-input-bg px-3.5 text-[14px] text-foreground placeholder:text-faint transition-colors ${
                                    errors.email ? 'border-danger' : 'border-line-strong'
                                }`}
                            />
                            {errors.email && <span className="block text-[12.5px] text-danger">{errors.email}</span>}
                        </label>

                        <div className="space-y-1.5 text-[13px]">
                            <label htmlFor="register-password" className="block font-medium text-soft">
                                Password
                            </label>
                            <div className="relative">
                                <input
                                    id="register-password"
                                    name="password"
                                    type={showPassword ? 'text' : 'password'}
                                    required
                                    autoComplete="new-password"
                                    aria-describedby="register-password-hint"
                                    aria-invalid={Boolean(errors.password) || undefined}
                                    className={`focus-ring h-10 w-full rounded-[9px] border bg-input-bg pr-14 pl-3.5 text-[14px] text-foreground placeholder:text-faint transition-colors ${
                                        errors.password ? 'border-danger' : 'border-line-strong'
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
                            <span id="register-password-hint" className="block text-[12px] text-faint">
                                At least 8 characters
                            </span>
                            {errors.password && (
                                <span className="block text-[12.5px] text-danger">{errors.password}</span>
                            )}
                        </div>

                        <button
                            type="submit"
                            disabled={processing}
                            className="focus-ring mt-1 inline-flex h-10 w-full items-center justify-center rounded-[9px] bg-foreground px-4 text-[14px] font-medium text-ink transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-50"
                        >
                            {processing ? 'Creating account...' : 'Sign up'}
                        </button>

                        <p className="pt-1 text-center text-[13px] text-muted">
                            Already have an account?{' '}
                            <Link
                                href="/login"
                                className="font-medium text-foreground underline decoration-line-strong underline-offset-4 hover:decoration-foreground"
                            >
                                Sign in
                            </Link>
                        </p>
                    </>
                )}
            </Form>
        </AuthLayout>
    );
}
