import { Form, Head, Link } from '@inertiajs/react';

import { Brand, Field, Panel, PrimaryButton, Shell } from '../../components/ui';

export default function Register() {
    return (
        <Shell>
            <Head title="Sign up — Charter" />
            <Brand />

            <Panel>
                <Form action="/register" method="post" className="space-y-5">
                    {({ errors, processing }) => (
                        <>
                            <Field label="Name" name="name" type="text" required autoComplete="name" error={errors.name} />
                            <Field label="Email" name="email" type="email" required autoComplete="email" error={errors.email} />
                            <Field
                                label="Password"
                                name="password"
                                type="password"
                                required
                                autoComplete="new-password"
                                hint="At least 8 characters"
                                error={errors.password}
                            />
                            <PrimaryButton type="submit" disabled={processing}>
                                Sign up
                            </PrimaryButton>
                            <p className="text-center text-sm text-muted">
                                Already have an account?{' '}
                                <Link
                                    href="/login"
                                    className="text-foreground underline decoration-line-strong underline-offset-4 hover:decoration-foreground"
                                >
                                    Sign in
                                </Link>
                            </p>
                        </>
                    )}
                </Form>
            </Panel>
        </Shell>
    );
}
