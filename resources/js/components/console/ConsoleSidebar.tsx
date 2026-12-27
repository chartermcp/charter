import { Link, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import type { SharedPageProps } from '../../types/console';
import { BrandMark } from '../ui';
import { AvatarBadge } from './AvatarBadge';
import { formatResourceName } from './format';
import { NavItem } from './NavItem';
import { useConsoleSidebar } from './SidebarContext';
import {
    AssistantIcon,
    BookOpenIcon,
    ChevronRightIcon,
    ClockListIcon,
    ExternalLinkIcon,
    FileCodeIcon,
    KeyIcon,
    LayersIcon,
    LogOutIcon,
    OverviewIcon,
    PanelLeftIcon,
    SearchIcon,
    ShieldIcon,
    SlidersIcon,
    UsersIcon,
    WebhookIcon,
} from './icons';

export function ConsoleSidebar() {
    const { url, props } = usePage<SharedPageProps>();
    const { collapsed, toggle, openCommandPalette } = useConsoleSidebar();
    const [resourcesOpen, setResourcesOpen] = useState(true);
    const consoleProps = props.console;
    const user = props.auth.user;

    if (!consoleProps || !user) {
        return null;
    }

    const path = url.split('?')[0];
    const isProfilePage = path === '/console/profile' || path.startsWith('/console/profile/');
    const isResourcesSection = path === '/console/resources' || path.startsWith('/console/resources/');
    const activeResourceMatch = path.match(/^\/console\/resources\/([^/]+)/);
    const activeResourceName = activeResourceMatch ? decodeURIComponent(activeResourceMatch[1]) : null;
    const firstResourceHref =
        consoleProps.resources.length > 0
            ? `/console/resources/${encodeURIComponent(consoleProps.resources[0].name)}/records`
            : '/console/resources';

    return (
        <aside
            aria-label="Console navigation"
            className={`fixed inset-y-0 left-0 z-30 flex flex-col border-r border-line bg-sidebar transition-[width] duration-150 ${
                collapsed ? 'w-[64px]' : 'w-[248px]'
            }`}
        >
            {/* Header: Charter mark + environment pill + collapse toggle */}
            <div
                className={`flex h-14 shrink-0 items-center border-b border-line ${
                    collapsed ? 'justify-center px-2' : 'justify-between px-3.5'
                }`}
            >
                <Link
                    href="/console"
                    className="focus-ring flex items-center gap-2.5 rounded-[8px] py-1 pr-1"
                    title="Charter Console"
                >
                    <span className="relative flex shrink-0 items-center">
                        <BrandMark className="size-6" />
                        {collapsed && (
                            <span
                                title={consoleProps.environment}
                                className="absolute -right-0.5 -bottom-0.5 size-2 rounded-full bg-success ring-2 ring-sidebar"
                            />
                        )}
                    </span>
                    {!collapsed && (
                        <>
                            <span className="text-[14.5px] font-semibold tracking-[-0.015em] text-foreground">
                                Charter
                            </span>
                            <span className="inline-flex items-center gap-1 rounded-full border border-success/25 bg-success/10 px-2 py-0.5 font-mono text-[10.5px] font-medium text-success">
                                <span aria-hidden className="size-1.5 rounded-full bg-success" />
                                {consoleProps.environment}
                            </span>
                        </>
                    )}
                </Link>

                {!collapsed && (
                    <button
                        type="button"
                        onClick={toggle}
                        title="Collapse sidebar"
                        aria-label="Collapse sidebar"
                        className="focus-ring flex size-7 items-center justify-center rounded-[7px] text-muted transition-colors hover:bg-surface hover:text-foreground"
                    >
                        <PanelLeftIcon className="size-4" />
                    </button>
                )}
            </div>

            {/* Quick jump search button */}
            <div className={`shrink-0 ${collapsed ? 'px-2 pt-3 pb-2' : 'px-3 pt-3 pb-2'}`}>
                <button
                    type="button"
                    onClick={openCommandPalette}
                    title="Jump to… (⌘K)"
                    aria-label="Jump to… (⌘K)"
                    className={`focus-ring flex items-center rounded-[8px] border border-transparent bg-surface/65 text-[13px] text-faint transition-colors hover:border-line hover:bg-surface hover:text-foreground ${
                        collapsed ? 'mx-auto size-9 justify-center' : 'h-8 w-full justify-between px-2.5'
                    }`}
                >
                    <span className="flex items-center gap-2">
                        <SearchIcon className="size-3.5" />
                        {!collapsed && <span>Jump to...</span>}
                    </span>
                    {!collapsed && (
                        <kbd className="rounded bg-surface-subtle px-1.5 py-0.5 font-mono text-[10px] text-faint">
                            ⌘K
                        </kbd>
                    )}
                </button>
            </div>

            {/* Navigation groups */}
            <nav className="flex-1 space-y-6 overflow-y-auto px-2.5 py-3">
                {/* Overview */}
                <div className="space-y-0.5">
                    <NavItem
                        href="/console"
                        label="Overview"
                        icon={<OverviewIcon className="size-[15px]" />}
                        active={path === '/console' || path === '/console/'}
                        collapsed={collapsed}
                    />
                </div>

                {/* Group 1: Resources + Field Library */}
                <div className="space-y-0.5">
                    {collapsed ? (
                        <NavItem
                            href={firstResourceHref}
                            label="Resources"
                            icon={<LayersIcon className="size-[15px]" />}
                            active={isResourcesSection}
                            collapsed
                        />
                    ) : (
                        <>
                            <button
                                type="button"
                                onClick={() => setResourcesOpen((open) => !open)}
                                aria-expanded={resourcesOpen}
                                className="focus-ring group flex w-full items-center justify-between rounded-[6px] px-2.5 pb-1.5 text-left text-[11px] font-medium tracking-[0.04em] text-faint uppercase transition-colors hover:text-muted"
                            >
                                <span className="flex items-center gap-1.5">
                                    <LayersIcon className="size-3.5 text-faint group-hover:text-muted" />
                                    <span>Resources</span>
                                    <span className="font-mono text-[10.5px] font-normal text-faint/80">
                                        {consoleProps.counts.resources}
                                    </span>
                                </span>
                                <ChevronRightIcon
                                    className={`size-3 text-faint transition-transform duration-150 ${
                                        resourcesOpen ? 'rotate-90' : ''
                                    }`}
                                />
                            </button>

                            {resourcesOpen && (
                                <div className="space-y-0.5 pl-3">
                                    {consoleProps.resources.length > 0 ? (
                                        consoleProps.resources.map((resource) => {
                                            const isCurrent = activeResourceName === resource.name;
                                            return (
                                                <Link
                                                    key={resource.name}
                                                    href={`/console/resources/${encodeURIComponent(resource.name)}/records`}
                                                    className={`focus-ring flex items-center justify-between gap-2 rounded-[8px] px-2.5 py-1.5 text-[13px] transition-colors ${
                                                        isCurrent
                                                            ? 'bg-surface font-medium text-foreground'
                                                            : 'font-normal text-muted hover:bg-surface/60 hover:text-foreground'
                                                    }`}
                                                >
                                                    <span className="truncate">
                                                        {formatResourceName(resource.name)}
                                                    </span>
                                                    <span className="flex shrink-0 items-center gap-1">
                                                        {!resource.enabled && (
                                                            <span className="rounded bg-surface-subtle px-1.5 py-0.5 font-mono text-[9.5px] font-medium text-faint">
                                                                Off
                                                            </span>
                                                        )}
                                                        {resource.readOnly && (
                                                            <span className="rounded border border-line bg-surface-subtle px-1 py-0.2 font-mono text-[9.5px] font-medium text-faint">
                                                                RO
                                                            </span>
                                                        )}
                                                    </span>
                                                </Link>
                                            );
                                        })
                                    ) : (
                                        <Link
                                            href="/console/resources"
                                            className="focus-ring block rounded-[8px] px-2.5 py-1.5 text-[13px] text-faint hover:bg-surface/60 hover:text-muted"
                                        >
                                            No resources yet
                                        </Link>
                                    )}
                                </div>
                            )}
                        </>
                    )}

                    <div className={collapsed ? '' : 'pt-1.5'}>
                        <NavItem
                            href="/console/fields"
                            label="Fields"
                            icon={<SlidersIcon className="size-[15px]" />}
                            active={path.startsWith('/console/fields')}
                            collapsed={collapsed}
                        />
                    </div>
                </div>

                {collapsed ? <hr className="mx-2 border-line" /> : null}

                {/* Group 2: Access Control */}
                <div className="space-y-0.5">
                    {!collapsed && (
                        <p className="px-2.5 pb-1.5 text-[11px] font-medium tracking-[0.04em] text-faint uppercase">
                            Access Control
                        </p>
                    )}

                    <NavItem
                        href="/console/permissions"
                        label="Roles & Permissions"
                        icon={<ShieldIcon className="size-[15px]" />}
                        active={path.startsWith('/console/permissions')}
                        collapsed={collapsed}
                    />

                    <NavItem
                        href="/console/users"
                        label="Users"
                        icon={<UsersIcon className="size-[15px]" />}
                        active={path.startsWith('/console/users')}
                        collapsed={collapsed}
                    />

                    <NavItem
                        href="/console/tokens"
                        label="API Tokens"
                        icon={<KeyIcon className="size-[15px]" />}
                        active={path.startsWith('/console/tokens')}
                        collapsed={collapsed}
                    />
                </div>

                {collapsed ? <hr className="mx-2 border-line" /> : null}

                {/* Group 3: System */}
                <div className="space-y-0.5">
                    {!collapsed && (
                        <p className="px-2.5 pb-1.5 text-[11px] font-medium tracking-[0.04em] text-faint uppercase">
                            System
                        </p>
                    )}

                    <NavItem
                        href="/console/assistant"
                        label="Assistant"
                        icon={<AssistantIcon className="size-[15px]" />}
                        active={path === '/console/assistant' || path.startsWith('/console/assistant/')}
                        collapsed={collapsed}
                    />

                    <NavItem
                        href="/console/webhooks"
                        label="Webhooks"
                        icon={<WebhookIcon className="size-[15px]" />}
                        active={path.startsWith('/console/webhooks')}
                        collapsed={collapsed}
                    />

                    <NavItem
                        href="/console/ledger"
                        label="Audit Ledger"
                        icon={<ClockListIcon className="size-[15px]" />}
                        active={path.startsWith('/console/ledger')}
                        collapsed={collapsed}
                    />

                    <NavItem
                        href="/console/config"
                        label="charter.toml"
                        icon={<FileCodeIcon className="size-[15px]" />}
                        active={path.startsWith('/console/config')}
                        collapsed={collapsed}
                    />

                    {consoleProps.docsEnabled && (
                        <NavItem
                            href="/docs"
                            label="API Docs"
                            icon={<BookOpenIcon className="size-[15px]" />}
                            collapsed={collapsed}
                            external
                            badge={<ExternalLinkIcon className="size-3.5 text-faint" />}
                        />
                    )}
                </div>
            </nav>

            {/* Collapsed expand toggle */}
            {collapsed && (
                <div className="flex justify-center border-t border-line py-2">
                    <button
                        type="button"
                        onClick={toggle}
                        title="Expand sidebar"
                        aria-label="Expand sidebar"
                        className="focus-ring flex size-9 items-center justify-center rounded-[8px] text-muted transition-colors hover:bg-surface hover:text-foreground"
                    >
                        <PanelLeftIcon className="size-4" />
                    </button>
                </div>
            )}

            {/* User profile footer */}
            <div className="shrink-0 border-t border-line p-2.5">
                {collapsed ? (
                    <div className="flex justify-center">
                        <Link
                            href="/console/profile"
                            title={`${user.name} (${consoleProps.userRole})`}
                            aria-current={isProfilePage ? 'page' : undefined}
                            className={`focus-ring rounded-full transition-shadow ${
                                isProfilePage ? 'ring-2 ring-accent/55 ring-offset-2 ring-offset-sidebar' : ''
                            }`}
                        >
                            <AvatarBadge name={user.name} size="md" />
                        </Link>
                    </div>
                ) : (
                    <div
                        className={`flex items-center gap-2.5 rounded-[10px] border px-2 py-1.5 transition-colors ${
                            isProfilePage
                                ? 'border-accent/45 bg-surface shadow-[0_1px_3px_color-mix(in_srgb,var(--accent)_14%,transparent)]'
                                : 'border-line bg-surface/80 hover:border-line-strong hover:bg-surface'
                        }`}
                    >
                        <Link
                            href="/console/profile"
                            aria-current={isProfilePage ? 'page' : undefined}
                            className="focus-ring flex min-w-0 flex-1 items-center gap-2.5 rounded-[7px]"
                        >
                            <AvatarBadge name={user.name} size="md" />
                            <div className="min-w-0 flex-1">
                                <p className="truncate text-[13px] font-semibold text-foreground">{user.name}</p>
                                <p
                                    className={`truncate font-mono text-[11px] ${
                                        isProfilePage ? 'text-accent-text' : 'text-faint'
                                    }`}
                                >
                                    {consoleProps.userRole}
                                </p>
                            </div>
                        </Link>
                        <button
                            type="button"
                            onClick={() => router.post('/logout')}
                            title="Sign out"
                            aria-label="Sign out"
                            className={`focus-ring flex size-7 shrink-0 items-center justify-center rounded-[7px] transition-colors hover:bg-surface-subtle hover:text-foreground ${
                                isProfilePage ? 'text-accent-text' : 'text-muted'
                            }`}
                        >
                            <LogOutIcon className="size-3.5" />
                        </button>
                    </div>
                )}
            </div>
        </aside>
    );
}
