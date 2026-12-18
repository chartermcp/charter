import { Head, Link, router, usePage } from '@inertiajs/react';

import { AuthLayout } from '../layouts/AuthLayout';
import type { SharedPageProps } from '../types/console';

interface Props {
    error: {
        status: number;
        message: string;
    };
}

type StepSegment = string | { code: string };
type NextStep = StepSegment[];
type Tone = 'danger' | 'warning' | 'neutral';

interface ErrorPresentation {
    code: string;
    title: string;
    summary: string;
    detail: string | null;
    nextSteps: NextStep[];
    tone: Tone;
}

interface ResolveContext {
    status: number;
    message: string;
    path: string;
    userEmail: string | null;
    hasConsole: boolean;
}

function cleanPath(url: string | undefined): string {
    if (!url) {
        return '/';
    }

    const queryIndex = url.indexOf('?');
    const hashIndex = url.indexOf('#');
    const cut = queryIndex === -1 ? hashIndex : hashIndex === -1 ? queryIndex : Math.min(queryIndex, hashIndex);

    return cut === -1 ? url : url.slice(0, cut) || '/';
}

function resolveError({ status, message, path, userEmail, hasConsole }: ResolveContext): ErrorPresentation {
    const trimmed = message.trim();
    const isConsolePath = path === '/console' || path.startsWith('/console/');
    const isDocsPath = path === '/docs' || path.startsWith('/docs/');

    switch (status) {
        case 403: {
            const customMessage = trimmed && trimmed.toLowerCase() !== 'forbidden' ? trimmed : null;

            if (isConsolePath && userEmail && !hasConsole) {
                return {
                    code: 'auth.forbidden',
                    title: 'Forbidden',
                    summary: customMessage ?? 'Console access requires an administrator role.',
                    detail: `Signed in as ${userEmail} on ${path}.`,
                    nextSteps: [
                        [
                            'Ask an administrator to grant your account console access, or run ',
                            { code: 'charter roles:assign' },
                            ' if you manage this instance.',
                        ],
                        ['Open ', { code: '/account' }, ' to manage your profile, password, and API tokens.'],
                        ['Sign out and sign in again with an administrator account.'],
                    ],
                    tone: 'danger',
                };
            }

            if (userEmail) {
                return {
                    code: 'auth.forbidden',
                    title: 'Forbidden',
                    summary: customMessage ?? 'You do not have permission to perform this action.',
                    detail: `Signed in as ${userEmail} on ${path}.`,
                    nextSteps: [
                        ['Confirm your role grants access to this resource and action.'],
                        ['Return to the previous page, or sign out to switch to an authorized account.'],
                    ],
                    tone: 'danger',
                };
            }

            return {
                code: 'auth.forbidden',
                title: 'Forbidden',
                summary: customMessage ?? 'You do not have permission to view this page.',
                detail: `Request to ${path} was refused without an authorized session.`,
                nextSteps: [
                    ['Sign in with an account that has permission to access this page.'],
                    ['Check with your administrator if you expected public access here.'],
                ],
                tone: 'danger',
            };
        }

        case 404: {
            if (isConsolePath) {
                return {
                    code: 'route.not_found',
                    title: 'Not Found',
                    summary: 'This console page or record could not be found.',
                    detail: `No matching console route or record at ${path}.`,
                    nextSteps: [
                        ['Check the URL for typos or confirm the resource or record still exists.'],
                        [
                            'If the console should be active here, verify ',
                            { code: 'CHARTER_DISABLE_CONSOLE' },
                            ' is not enabled.',
                        ],
                        [
                            hasConsole
                                ? 'Return to the console overview to navigate from the sidebar.'
                                : userEmail
                                  ? 'Return to your account page.'
                                  : 'Sign in to access your workspace.',
                        ],
                    ],
                    tone: 'neutral',
                };
            }

            if (isDocsPath) {
                return {
                    code: 'route.not_found',
                    title: 'Not Found',
                    summary: 'This documentation page could not be found.',
                    detail: `No documentation entry matched ${path}.`,
                    nextSteps: [
                        ['Check the resource or action name in the URL.'],
                        ['Start from ', { code: '/docs' }, ' to browse available API endpoints.'],
                        ['If docs are unavailable on this instance, check ', { code: 'CHARTER_DISABLE_DOCS' }, '.'],
                    ],
                    tone: 'neutral',
                };
            }

            if (path === '/register') {
                return {
                    code: 'route.not_found',
                    title: 'Not Found',
                    summary: 'Self-service registration is not enabled on this instance.',
                    detail: `Path ${path} is disabled by server configuration.`,
                    nextSteps: [
                        ['Sign in with an existing account or your configured SSO provider.'],
                        ['Ask an administrator to create or invite an account for you.'],
                    ],
                    tone: 'neutral',
                };
            }

            return {
                code: 'route.not_found',
                title: 'Not Found',
                summary: 'This page could not be found.',
                detail: `No route matched ${path}.`,
                nextSteps: [
                    ['Check the URL for typos or an outdated bookmark.'],
                    [
                        hasConsole
                            ? 'Return to the console to continue working.'
                            : userEmail
                              ? 'Return to your account page.'
                              : 'Sign in to access your workspace.',
                    ],
                ],
                tone: 'neutral',
            };
        }

        case 400:
            return {
                code: 'http.bad_request',
                title: 'Bad Request',
                summary: 'The request could not be processed as sent.',
                detail: `Invalid parameters or malformed request at ${path}.`,
                nextSteps: [
                    ['Check the query string or form input for invalid values.'],
                    ['Go back to the previous page and submit the request again.'],
                ],
                tone: 'warning',
            };

        case 401:
            return {
                code: 'auth.unauthenticated',
                title: 'Unauthorized',
                summary: 'Authentication is required to view this page.',
                detail: `No active session was found for ${path}.`,
                nextSteps: [
                    ['Sign in to start a fresh session and retry.'],
                    ['Confirm your browser allows session cookies for this host.'],
                ],
                tone: 'warning',
            };

        case 405:
            return {
                code: 'http.method_not_allowed',
                title: 'Method Not Allowed',
                summary: 'This route does not accept the requested HTTP method.',
                detail: `Unsupported request method on ${path}.`,
                nextSteps: [
                    ['Go back and trigger the action directly from the interface.'],
                    ['If calling an API endpoint, verify the method in ', { code: '/docs' }, '.'],
                ],
                tone: 'warning',
            };

        case 419:
            return {
                code: 'auth.session_expired',
                title: 'Page Expired',
                summary: 'Your security token expired before the form was submitted.',
                detail: `Session verification failed on ${path}.`,
                nextSteps: [
                    ['Reload the page to refresh your session token.'],
                    ['Submit the form again once the page reloads.'],
                ],
                tone: 'warning',
            };

        case 429:
            return {
                code: 'http.rate_limited',
                title: 'Too Many Requests',
                summary: 'Too many requests were sent in a short period.',
                detail: `Rate limit triggered on ${path}.`,
                nextSteps: [
                    ['Wait about a minute for the rate limit window to reset.'],
                    ['Retry once after the cooldown rather than sending repeated requests.'],
                ],
                tone: 'warning',
            };

        case 503:
            return {
                code: 'runtime.unavailable',
                title: 'Service Unavailable',
                summary: 'Charter is temporarily unable to handle this request.',
                detail: 'The server may be restarting, running migrations, or unable to reach its database.',
                nextSteps: [
                    ['Wait a few moments and reload the page.'],
                    ['If you run this instance, check ', { code: '/up' }, ' and verify Postgres is reachable.'],
                ],
                tone: 'danger',
            };

        default:
            if (status >= 500) {
                return {
                    code: 'runtime.internal',
                    title: status === 500 ? 'Server Error' : trimmed || 'Server Error',
                    summary: 'Something went wrong while handling your request.',
                    detail: `Unexpected server failure on ${path}.`,
                    nextSteps: [
                        ['Reload the page to see if the failure was transient.'],
                        ['If you manage this server, inspect the application logs for the error trace.'],
                        ['If you can reproduce it, report the path and time of failure.'],
                    ],
                    tone: 'danger',
                };
            }

            return {
                code: `http.${status}`,
                title: trimmed || 'Request Failed',
                summary: trimmed || 'The request could not be completed.',
                detail: `Received HTTP ${status} on ${path}.`,
                nextSteps: [
                    ['Go back to the previous page and try again.'],
                    ['Return to your workspace home if the issue persists.'],
                ],
                tone: 'warning',
            };
    }
}

const TONE_BADGE: Record<Tone, string> = {
    danger: 'border-danger/30 bg-danger/10 text-danger',
    warning: 'border-warning/30 bg-warning/10 text-warning',
    neutral: 'border-line-strong bg-surface-subtle text-soft',
};

function renderStep(segments: NextStep) {
    return segments.map((segment, index) =>
        typeof segment === 'string' ? (
            <span key={index}>{segment}</span>
        ) : (
            <code
                key={index}
                className="rounded-[5px] border border-line bg-code-bg px-1.5 py-0.5 font-mono text-[12px] text-foreground"
            >
                {segment.code}
            </code>
        ),
    );
}

export default function Error({ error }: Props) {
    const page = usePage<Partial<SharedPageProps>>();
    const user = page.props.auth?.user ?? null;
    const hasConsole = Boolean(page.props.console);
    const statusNotice = typeof page.props.status === 'string' ? page.props.status : null;
    const path = cleanPath(page.url);

    const presentation = resolveError({
        status: error.status,
        message: error.message,
        path,
        userEmail: user?.email ?? null,
        hasConsole,
    });

    const isRetryable = error.status === 419 || error.status === 429 || error.status >= 500;
    const homeHref = hasConsole ? '/console' : user ? '/account' : '/login';
    const homeLabel = hasConsole ? 'Go to console' : user ? 'Go to account' : 'Sign in';

    const handleBack = () => {
        if (typeof window !== 'undefined' && window.history.length > 1) {
            window.history.back();
            return;
        }
        router.visit(homeHref);
    };

    return (
        <AuthLayout status={statusNotice} maxWidthClassName="max-w-[520px]">
            <Head title={`${error.status} ${presentation.title} — Charter`} />

            <div className="space-y-5">
                <div className="space-y-3">
                    <div className="flex flex-wrap items-center gap-2">
                        <span
                            className={`inline-flex items-center rounded-[7px] border px-2 py-0.5 font-mono text-[12px] font-semibold tabular-nums ${TONE_BADGE[presentation.tone]}`}
                        >
                            {error.status}
                        </span>
                        <span className="font-mono text-[12.5px] text-muted">error[{presentation.code}]</span>
                    </div>

                    <h1 className="text-[17px] leading-snug font-semibold tracking-[-0.015em] text-foreground">
                        {presentation.summary}
                    </h1>

                    {presentation.detail && (
                        <p className="rounded-[10px] border border-line bg-code-bg px-3.5 py-2.5 font-mono text-[12.5px] leading-relaxed break-words text-soft">
                            {presentation.detail}
                        </p>
                    )}
                </div>

                {presentation.nextSteps.length > 0 && (
                    <section aria-labelledby="error-next-steps" className="border-t border-line pt-4">
                        <h2
                            id="error-next-steps"
                            className="font-mono text-[11.5px] font-medium tracking-[0.04em] text-faint uppercase"
                        >
                            next steps
                        </h2>
                        <ol className="mt-2.5 space-y-2">
                            {presentation.nextSteps.map((step, index) => (
                                <li
                                    key={index}
                                    className="flex items-start gap-2.5 text-[13.5px] leading-relaxed text-soft"
                                >
                                    <span className="mt-0.5 shrink-0 font-mono text-[12px] tabular-nums text-faint select-none">
                                        {index + 1}.
                                    </span>
                                    <span>{renderStep(step)}</span>
                                </li>
                            ))}
                        </ol>
                    </section>
                )}

                <div className="flex flex-wrap items-center gap-2.5 pt-1">
                    {isRetryable ? (
                        <button
                            type="button"
                            onClick={() => window.location.reload()}
                            className="focus-ring inline-flex h-10 min-w-[140px] flex-1 items-center justify-center rounded-[9px] bg-foreground px-4 text-[13.5px] font-medium text-ink transition-colors hover:bg-[var(--btn-primary-hover)]"
                        >
                            Reload page
                        </button>
                    ) : (
                        <Link
                            href={homeHref}
                            className="focus-ring inline-flex h-10 min-w-[140px] flex-1 items-center justify-center rounded-[9px] bg-foreground px-4 text-[13.5px] font-medium text-ink transition-colors hover:bg-[var(--btn-primary-hover)]"
                        >
                            {homeLabel}
                        </Link>
                    )}

                    <button
                        type="button"
                        onClick={handleBack}
                        className="focus-ring inline-flex h-10 items-center justify-center rounded-[9px] border border-line-strong bg-input-bg px-4 text-[13.5px] font-medium text-foreground transition-colors hover:bg-surface-subtle"
                    >
                        Go back
                    </button>

                    {error.status === 403 && user && (
                        <button
                            type="button"
                            onClick={() => router.post('/logout')}
                            className="focus-ring inline-flex h-10 items-center justify-center rounded-[9px] border border-line-strong bg-input-bg px-4 text-[13.5px] font-medium text-foreground transition-colors hover:bg-surface-subtle"
                        >
                            Sign out
                        </button>
                    )}
                </div>
            </div>
        </AuthLayout>
    );
}
