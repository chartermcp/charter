import { useEffect, useRef } from 'react';
import { Link } from '@inertiajs/react';

import { ReadOnlyBadge } from './ReadOnlyBadge';
import type { DocsActive, DocsNav as DocsNavData, DocsNavGroup } from './types';

const focusRing = 'focus-ring';
const groupLabel = 'mb-1.5 pl-2.5 text-[11px] font-bold tracking-[0.08em] text-muted uppercase';

function parentClass(active: boolean, expanded: boolean, inDrawer: boolean): string {
    const height = inDrawer ? 'min-h-11 py-2' : 'h-8';
    if (active) {
        return `flex ${height} items-center justify-between gap-2 rounded-[8px] bg-surface px-2.5 text-[13px] font-semibold text-foreground ${focusRing}`;
    }

    return `flex ${height} items-center justify-between gap-2 rounded-[8px] px-2.5 text-[13px] transition-colors ${focusRing} ${
        expanded ? 'font-semibold text-foreground' : 'font-medium text-muted hover:text-foreground'
    }`;
}

function childClass(active: boolean, inDrawer: boolean): string {
    const height = inDrawer ? 'min-h-11 py-2' : 'h-7';
    if (active) {
        return `flex ${height} items-center gap-[7px] rounded-[7px] bg-surface px-2 text-[13px] font-semibold text-accent-text ${focusRing}`;
    }

    return `flex ${height} items-center rounded-[7px] px-2 text-[13px] text-muted transition-colors hover:text-foreground ${focusRing}`;
}

export function DocsNav({
    nav,
    active,
    onNavigate,
    inDrawer = false,
}: {
    nav: DocsNavData;
    active: DocsActive;
    onNavigate?: () => void;
    inDrawer?: boolean;
}) {
    const navRef = useRef<HTMLElement>(null);
    const activeKey = `${active.group}:${active.name ?? ''}:${active.action ?? ''}`;

    useEffect(() => {
        if (inDrawer) return;
        const current = navRef.current?.querySelector<HTMLElement>('[aria-current="page"]');
        current?.scrollIntoView({ block: 'nearest' });
    }, [activeKey, inDrawer]);

    const overviewActive = active.group === 'overview';
    const errorsActive = active.group === 'errors';

    return (
        <nav ref={navRef} aria-label="Documentation" className="space-y-5 px-0.5 py-1">
            <div>
                <Link
                    href="/docs"
                    className={parentClass(overviewActive, false, inDrawer)}
                    aria-current={overviewActive ? 'page' : undefined}
                    onClick={onNavigate}
                >
                    <span className="flex min-w-0 items-center gap-2">
                        {overviewActive && (
                            <span aria-hidden="true" className="size-[5px] shrink-0 rounded-full bg-accent" />
                        )}
                        <span className="truncate">Overview</span>
                    </span>
                </Link>
            </div>

            <div>
                <p className={groupLabel}>Account</p>
                <ul className="space-y-0.5">
                    <li>
                        <GroupItem
                            group={nav.authentication}
                            expanded={active.group === 'authentication'}
                            activeAction={active.group === 'authentication' ? active.action : undefined}
                            onNavigate={onNavigate}
                            inDrawer={inDrawer}
                        />
                    </li>
                    <li>
                        <GroupItem
                            group={nav.user}
                            expanded={active.group === 'user'}
                            activeAction={active.group === 'user' ? active.action : undefined}
                            onNavigate={onNavigate}
                            inDrawer={inDrawer}
                        />
                    </li>
                </ul>
            </div>

            <div>
                <p className={groupLabel}>Resources</p>
                <ul className="space-y-0.5">
                    {nav.resources.map((resource) => {
                        const expanded = active.group === 'resource' && active.name === resource.name;
                        const objectActive = expanded && (!active.action || active.action === 'object');
                        return (
                            <li key={resource.name}>
                                <Link
                                    href={resource.href}
                                    className={parentClass(objectActive, expanded, inDrawer)}
                                    aria-current={objectActive ? 'page' : undefined}
                                    onClick={onNavigate}
                                >
                                    <span className="flex min-w-0 items-center gap-2">
                                        {objectActive && (
                                            <span
                                                aria-hidden="true"
                                                className="size-[5px] shrink-0 rounded-full bg-accent"
                                            />
                                        )}
                                        <span className="truncate" title={resource.label}>
                                            {resource.label}
                                        </span>
                                    </span>
                                    {resource.readOnly && <ReadOnlyBadge compact />}
                                </Link>
                                {expanded && resource.actions.length > 0 && (
                                    <ul className="mt-1 ml-4 space-y-0.5 border-l border-line pl-2.5">
                                        {resource.actions.map((action) => {
                                            const actionActive = active.action === action.id;
                                            return (
                                                <li key={action.id}>
                                                    <Link
                                                        href={action.href}
                                                        className={childClass(!!actionActive, inDrawer)}
                                                        aria-current={actionActive ? 'page' : undefined}
                                                        onClick={onNavigate}
                                                    >
                                                        {actionActive && (
                                                            <span
                                                                aria-hidden="true"
                                                                className="size-1 shrink-0 rounded-full bg-accent"
                                                            />
                                                        )}
                                                        <span>{action.label}</span>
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

            <div>
                <p className={groupLabel}>Reference</p>
                <Link
                    href="/docs/errors"
                    className={parentClass(errorsActive, false, inDrawer)}
                    aria-current={errorsActive ? 'page' : undefined}
                    onClick={onNavigate}
                >
                    <span className="flex min-w-0 items-center gap-2">
                        {errorsActive && (
                            <span aria-hidden="true" className="size-[5px] shrink-0 rounded-full bg-accent" />
                        )}
                        <span className="truncate">Errors</span>
                    </span>
                </Link>
            </div>
        </nav>
    );
}

function GroupItem({
    group,
    expanded,
    activeAction,
    onNavigate,
    inDrawer,
}: {
    group: DocsNavGroup;
    expanded: boolean;
    activeAction?: string;
    onNavigate?: () => void;
    inDrawer: boolean;
}) {
    const objectActive = expanded && (!activeAction || activeAction === 'object');

    return (
        <div>
            <Link
                href={group.href}
                className={parentClass(objectActive, expanded, inDrawer)}
                aria-current={objectActive ? 'page' : undefined}
                onClick={onNavigate}
            >
                <span className="flex min-w-0 items-center gap-2">
                    {objectActive && <span aria-hidden="true" className="size-[5px] shrink-0 rounded-full bg-accent" />}
                    <span className="truncate" title={group.label}>
                        {group.label}
                    </span>
                </span>
            </Link>
            {expanded && group.actions.length > 0 && (
                <ul className="mt-1 ml-4 space-y-0.5 border-l border-line pl-2.5">
                    {group.actions.map((action) => {
                        const actionActive = activeAction === action.id;
                        return (
                            <li key={action.id}>
                                <Link
                                    href={action.href}
                                    className={childClass(actionActive, inDrawer)}
                                    aria-current={actionActive ? 'page' : undefined}
                                    onClick={onNavigate}
                                >
                                    {actionActive && (
                                        <span aria-hidden="true" className="size-1 shrink-0 rounded-full bg-accent" />
                                    )}
                                    <span>{action.label}</span>
                                </Link>
                            </li>
                        );
                    })}
                </ul>
            )}
        </div>
    );
}
