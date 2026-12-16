import { Link } from '@inertiajs/react';

import type { DocsActive, DocsActionLink, DocsNav as DocsNavData, DocsNavGroup } from './types';

const focusRing = 'rounded-sm outline-none focus-visible:shadow-[0_0_0_3px_var(--glow)]';

function parentClass(active: boolean): string {
    return `block rounded-sm px-2.5 py-2 text-sm transition-colors ${focusRing} ${
        active ? 'bg-surface font-medium text-accent-text' : 'text-muted hover:text-foreground'
    }`;
}

function childClass(active: boolean): string {
    return `block rounded-sm py-1.5 pr-2 pl-3 text-[13px] transition-colors ${focusRing} ${
        active ? 'font-medium text-accent-text' : 'text-muted hover:text-foreground'
    }`;
}

export function DocsNav({
    nav,
    active,
    onNavigate,
}: {
    nav: DocsNavData;
    active: DocsActive;
    onNavigate?: () => void;
}) {
    return (
        <nav aria-label="Documentation" className="space-y-6 px-3 py-6">
            <Link
                href="/docs"
                className={parentClass(active.group === 'overview')}
                aria-current={active.group === 'overview' ? 'page' : undefined}
                onClick={onNavigate}
            >
                Overview
            </Link>

            <div>
                <p className="mb-1 px-2.5 text-[11px] font-medium tracking-[0.16em] text-faint uppercase">Account</p>
                <ul>
                    <li>
                        <GroupItem
                            group={nav.authentication}
                            expanded={active.group === 'authentication'}
                            activeAction={active.group === 'authentication' ? active.action : undefined}
                            onNavigate={onNavigate}
                        />
                    </li>
                    <li>
                        <GroupItem
                            group={nav.user}
                            expanded={active.group === 'user'}
                            activeAction={active.group === 'user' ? active.action : undefined}
                            onNavigate={onNavigate}
                        />
                    </li>
                </ul>
            </div>

            <div>
                <p className="mb-1 px-2.5 text-[11px] font-medium tracking-[0.16em] text-faint uppercase">Resources</p>
                <ul>
                    {nav.resources.map((resource) => {
                        const expanded = active.group === 'resource' && active.name === resource.name;
                        return (
                            <li key={resource.name}>
                                <Link
                                    href={resource.href}
                                    className={parentClass(expanded && (!active.action || active.action === 'object'))}
                                    aria-current={
                                        expanded && (!active.action || active.action === 'object') ? 'page' : undefined
                                    }
                                    aria-expanded={expanded}
                                    onClick={onNavigate}
                                >
                                    {resource.label}
                                </Link>
                                {expanded && (
                                    <ul className="mt-1 ml-4 border-l border-line">
                                        <li>
                                            <Link
                                                href={resource.href}
                                                className={childClass(!active.action || active.action === 'object')}
                                                aria-current={
                                                    !active.action || active.action === 'object' ? 'page' : undefined
                                                }
                                                onClick={onNavigate}
                                            >
                                                Object
                                            </Link>
                                        </li>
                                        {resource.actions.map((action) => {
                                            const actionActive = active.action === action.id;
                                            return (
                                                <li key={action.id}>
                                                    <Link
                                                        href={action.href}
                                                        className={childClass(!!actionActive)}
                                                        aria-current={actionActive ? 'page' : undefined}
                                                        onClick={onNavigate}
                                                    >
                                                        {action.label}
                                                    </Link>
                                                </li>
                                            );
                                        })}
                                    </ul>
                                )}
                            </li>
                        );
                    })}
                </ul>
            </div>
        </nav>
    );
}

function GroupItem({
    group,
    expanded,
    activeAction,
    onNavigate,
}: {
    group: DocsNavGroup;
    expanded: boolean;
    activeAction?: string;
    onNavigate?: () => void;
}) {
    return (
        <div>
            <Link
                href={group.href}
                className={parentClass(expanded && !activeAction)}
                aria-current={expanded && !activeAction ? 'page' : undefined}
                aria-expanded={group.actions.length > 0 ? expanded : undefined}
                onClick={onNavigate}
            >
                {group.label}
            </Link>
            {expanded && (
                <ActionChildren actions={group.actions} activeId={activeAction} onNavigate={onNavigate} />
            )}
        </div>
    );
}

function ActionChildren({
    actions,
    activeId,
    onNavigate,
}: {
    actions: DocsActionLink[];
    activeId?: string;
    onNavigate?: () => void;
}) {
    if (actions.length === 0) return null;

    return (
        <ul className="mt-1 ml-4 border-l border-line">
            {actions.map((action) => {
                const actionActive = activeId === action.id;
                return (
                    <li key={action.id}>
                        <Link
                            href={action.href}
                            className={childClass(!!actionActive)}
                            aria-current={actionActive ? 'page' : undefined}
                            onClick={onNavigate}
                        >
                            {action.label}
                        </Link>
                    </li>
                );
            })}
        </ul>
    );
}
