import { Link } from '@inertiajs/react';

import { MethodLabel } from './MethodLabel';
import type { DocsActionLink } from './types';

const focusRing = 'focus-ring';

export function ActionList({ actions, activeId }: { actions: DocsActionLink[]; activeId?: string | null }) {
    if (actions.length === 0) {
        return <p className="text-sm text-muted">No actions in this section.</p>;
    }

    return (
        <ul className="border-t border-line">
            {actions.map((action) => {
                const active = activeId === action.id;
                return (
                    <li key={action.id} className="border-b border-line">
                        <Link
                            href={action.href}
                            className={`group flex min-w-0 items-start gap-3.5 py-3 transition-colors sm:items-center ${focusRing} ${
                                active ? 'text-accent-text' : 'text-foreground hover:text-accent-text'
                            }`}
                            aria-current={active ? 'page' : undefined}
                        >
                            <span className="flex w-[62px] shrink-0 items-center pt-0.5 sm:pt-0">
                                <MethodLabel method={action.method} fixed />
                            </span>
                            <span className="flex min-w-0 flex-1 flex-col gap-0.5 sm:flex-row sm:items-baseline sm:justify-between sm:gap-4">
                                <span className="min-w-0 text-sm font-medium">{action.summary}</span>
                                <code className="min-w-0 font-mono text-[12px] break-all text-faint sm:text-right">
                                    {action.path}
                                </code>
                            </span>
                        </Link>
                    </li>
                );
            })}
        </ul>
    );
}
