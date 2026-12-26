import { Link } from '@inertiajs/react';

import { ActionSection } from '../../components/docs/ActionSection';
import { DocsLayout } from '../../components/docs/DocsLayout';
import { DocsLogin } from '../../components/docs/DocsLogin';
import type { DocsActionLink, DocsActionProps, DocsNav } from '../../components/docs/types';

const focusRing = 'focus-ring';

function siblingActions(nav: DocsNav, parentId: string): DocsActionLink[] {
    if (parentId === 'authentication') return nav.authentication.actions;
    if (parentId === 'user') return nav.user.actions;
    return nav.resources.find((resource) => resource.name === parentId)?.actions ?? [];
}

export default function Action({ nav, parent, action }: DocsActionProps) {
    const active =
        parent.id === 'authentication' || parent.id === 'user'
            ? { group: parent.id as 'authentication' | 'user', action: action.id }
            : { group: 'resource' as const, name: parent.id, action: action.id };

    const siblings = siblingActions(nav, parent.id);
    const currentIndex = siblings.findIndex((item) => item.id === action.id);
    const previous = currentIndex > 0 ? siblings[currentIndex - 1] : null;
    const next = currentIndex >= 0 && currentIndex < siblings.length - 1 ? siblings[currentIndex + 1] : null;
    const loginPage = action.id === 'issue-token' || action.id === 'issue-token-from-session';
    const resource = nav.resources.find((item) => item.name === parent.id);

    return (
        <DocsLayout title={loginPage ? 'Log in' : action.summary} nav={nav} active={active}>
            <nav aria-label="Breadcrumb" className="mb-3 flex items-center gap-2 text-[13px]">
                <Link
                    href={parent.href}
                    className={`rounded-sm font-medium text-muted transition-colors hover:text-foreground ${focusRing}`}
                >
                    {parent.label}
                </Link>
                <span aria-hidden="true" className="text-line-strong">
                    /
                </span>
                <span className="font-medium text-foreground">{loginPage ? 'Issue token' : action.label}</span>
            </nav>

            {loginPage ? (
                <DocsLogin nav={nav} action={action} />
            ) : (
                <ActionSection
                    action={action}
                    objectHref={parent.index == null ? parent.href : undefined}
                    nav={nav}
                    resourceLabel={resource?.label.toLowerCase()}
                />
            )}

            {(previous || next) && (
                <nav
                    aria-label="Adjacent endpoints"
                    className="mt-12 flex max-w-[52rem] flex-wrap items-center justify-between gap-4 border-t border-line pt-5 text-[13px]"
                >
                    <div>
                        {previous && (
                            <Link
                                href={previous.href}
                                className={`inline-flex items-center gap-1.5 rounded-sm font-medium text-muted transition-colors hover:text-accent-text ${focusRing}`}
                            >
                                <span aria-hidden="true">←</span>
                                <span>{previous.summary}</span>
                            </Link>
                        )}
                    </div>
                    <div>
                        {next && (
                            <Link
                                href={next.href}
                                className={`inline-flex items-center gap-1.5 rounded-sm font-medium text-muted transition-colors hover:text-accent-text ${focusRing}`}
                            >
                                <span>{next.summary}</span>
                                <span aria-hidden="true">→</span>
                            </Link>
                        )}
                    </div>
                </nav>
            )}
        </DocsLayout>
    );
}
