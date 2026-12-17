import { Link } from '@inertiajs/react';

import { ActionSection } from '../../components/docs/ActionSection';
import { DocsLayout } from '../../components/docs/DocsLayout';
import type { DocsActionProps } from '../../components/docs/types';

const focusRing = 'focus-ring';

export default function Action({ nav, parent, action }: DocsActionProps) {
    const active =
        parent.id === 'authentication' || parent.id === 'user'
            ? { group: parent.id as 'authentication' | 'user', action: action.id }
            : { group: 'resource' as const, name: parent.id, action: action.id };

    return (
        <DocsLayout title={action.summary} nav={nav} active={active}>
            <p className="mb-6 max-w-[48rem] text-sm text-muted">
                <Link href={parent.href} className={`underline decoration-line-strong underline-offset-4 ${focusRing}`}>
                    {parent.label}
                </Link>
                <span className="mx-2 text-faint">/</span>
                <span className="text-soft">{action.label}</span>
            </p>
            <ActionSection
                action={action}
                objectHref={parent.index == null ? parent.href : undefined}
            />
        </DocsLayout>
    );
}
