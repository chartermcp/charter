import { Link } from '@inertiajs/react';

import { MethodLabel } from './MethodLabel';
import type { DocsActionLink } from './types';

const focusRing = 'focus-ring';

export function ActionList({
    actions,
    activeId,
}: {
    actions: DocsActionLink[];
    activeId?: string | null;
}) {
    if (actions.length === 0) {
        return <p className="text-sm text-muted">No actions in this section.</p>;
    }

    return (
        <ul className="divide-y divide-line">
            {actions.map((action) => {
                const active = activeId === action.id;
                return (
                    <li key={action.id}>
                        <Link
                            href={action.href}
                            className={`flex min-w-0 items-start gap-3 py-3.5 ${focusRing} ${
                                active ? 'text-accent-text' : 'text-foreground hover:text-accent-text'
                            }`}
                            aria-current={active ? 'page' : undefined}
                        >
                            <MethodLabel method={action.method} />
                            <span className="flex min-w-0 flex-1 flex-col gap-0.5 sm:flex-row sm:items-baseline sm:gap-3">
                                <span className="min-w-0 flex-1 text-sm font-medium">{action.summary}</span>
                                <code className="font-mono text-[12px] text-faint sm:shrink-0">{action.path}</code>
                            </span>
                        </Link>
                    </li>
                );
            })}
        </ul>
    );
}
