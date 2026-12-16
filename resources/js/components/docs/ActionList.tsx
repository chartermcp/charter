import { Link } from '@inertiajs/react';

import { MethodLabel } from './MethodLabel';
import type { DocsActionLink } from './types';

const focusRing = 'outline-none focus-visible:shadow-[0_0_0_3px_var(--glow)]';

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
                            className={`flex min-w-0 items-baseline gap-3 py-3.5 ${focusRing} ${
                                active ? 'text-accent-text' : 'text-foreground hover:text-accent-text'
                            }`}
                            aria-current={active ? 'page' : undefined}
                        >
                            <MethodLabel method={action.method} />
                            <span className="min-w-0 flex-1 truncate text-sm font-medium">{action.summary}</span>
                            <code className="hidden shrink-0 font-mono text-[12px] text-faint sm:inline">
                                {action.path}
                            </code>
                        </Link>
                    </li>
                );
            })}
        </ul>
    );
}
