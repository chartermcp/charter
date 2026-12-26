import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Head, Link, router } from '@inertiajs/react';

import { BrandMark } from '../ui';
import { loginHref } from './docsMeta';
import { DocsNav } from './DocsNav';
import { MethodLabel } from './MethodLabel';
import { NavDrawer } from './NavDrawer';
import { tokenDisplayName, tokenInitials } from './token';
import type { DocsActive, DocsNav as DocsNavData } from './types';
import { useDocsToken } from './useDocsToken';

interface SearchEntry {
    id: string;
    label: string;
    section: string;
    href: string;
    method?: string;
    path?: string;
    keywords?: string;
}

const ERROR_ENTRIES: SearchEntry[] = [
    {
        id: 'error:400',
        label: '400 Bad Request',
        section: 'Errors',
        href: '/docs/errors#400',
        path: 'bad_request · invalid_query_param',
        keywords: '400 bad_request invalid_json invalid_query_param field_not_sortable field_not_searchable',
    },
    {
        id: 'error:401',
        label: '401 Unauthorized',
        section: 'Errors',
        href: '/docs/errors#401',
        path: 'unauthenticated',
        keywords: '401 unauthenticated token bearer auth',
    },
    {
        id: 'error:403',
        label: '403 Forbidden',
        section: 'Errors',
        href: '/docs/errors#403',
        path: 'forbidden',
        keywords: '403 forbidden role permission read-only',
    },
    {
        id: 'error:404',
        label: '404 Not Found',
        section: 'Errors',
        href: '/docs/errors#404',
        path: 'not_found',
        keywords: '404 not_found missing',
    },
    {
        id: 'error:409',
        label: '409 Conflict',
        section: 'Errors',
        href: '/docs/errors#409',
        path: 'conflict · type_mismatch',
        keywords: '409 conflict unique type_mismatch',
    },
    {
        id: 'error:422',
        label: '422 Unprocessable Entity',
        section: 'Errors',
        href: '/docs/errors#422',
        path: 'required · invalid_value',
        keywords: '422 validation required unknown_field invalid_type invalid_value pointer',
    },
];

export function DocsLayout({
    title,
    nav,
    active,
    children,
}: {
    title: string;
    nav: DocsNavData;
    active: DocsActive;
    children: ReactNode;
}) {
    const [open, setOpen] = useState(false);
    const [searchOpen, setSearchOpen] = useState(false);
    const [isMac, setIsMac] = useState(false);
    const close = useCallback(() => setOpen(false), []);
    const closeSearch = useCallback(() => setSearchOpen(false), []);
    const menuRef = useRef<HTMLButtonElement>(null);
    const searchTriggerRef = useRef<HTMLButtonElement>(null);
    const stored = useDocsToken();

    useEffect(() => {
        setIsMac(/Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent));
    }, []);

    useEffect(() => {
        const onKeyDown = (event: KeyboardEvent) => {
            if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
                event.preventDefault();
                setSearchOpen((prev) => !prev);
            }
        };
        document.addEventListener('keydown', onKeyDown);
        return () => document.removeEventListener('keydown', onKeyDown);
    }, []);

    const pageInert = open || searchOpen;

    return (
        <div className="min-h-svh overflow-x-clip bg-bg text-foreground">
            <Head title={`${title} — Charter docs`} />

            <header className="sticky top-0 z-30 border-b border-line bg-bg/95 backdrop-blur-sm" inert={searchOpen}>
                <div className="mx-auto grid h-[60px] w-full max-w-[1320px] grid-cols-[1fr_auto] items-center gap-3 px-4 sm:grid-cols-[minmax(0,1fr)_minmax(12rem,22rem)_minmax(0,1fr)] sm:px-6 lg:px-10">
                    <div className="flex min-w-0 items-center gap-3">
                        <button
                            ref={menuRef}
                            type="button"
                            className="focus-ring inline-flex size-11 shrink-0 items-center justify-center rounded-[8px] hover:bg-surface lg:hidden"
                            aria-expanded={open}
                            aria-controls="docs-nav"
                            aria-label={open ? 'Close navigation' : 'Open navigation'}
                            onClick={() => setOpen((value) => !value)}
                        >
                            <MenuIcon open={open} />
                        </button>

                        <div className="flex min-w-0 items-center gap-3" inert={open}>
                            <Link href="/docs" className="focus-ring flex min-w-0 items-center gap-2.5 rounded-sm">
                                <BrandMark className="size-6 shrink-0" />
                                <span className="flex items-center gap-1.5">
                                    <span className="text-[15px] font-bold tracking-[-0.02em] text-foreground">
                                        Charter
                                    </span>
                                    <span className="text-sm text-line-strong">/</span>
                                    <span className="text-sm font-medium text-muted">Docs</span>
                                </span>
                            </Link>

                            <span className="hidden items-center rounded-full bg-success/12 px-2 py-0.5 font-mono text-[11px] font-semibold text-[#14532D] sm:inline-flex dark:text-success">
                                v1
                            </span>
                        </div>
                    </div>

                    <div className="hidden justify-center sm:flex" inert={open || searchOpen}>
                        <button
                            ref={searchTriggerRef}
                            type="button"
                            onClick={() => setSearchOpen(true)}
                            aria-label="Search documentation"
                            className="focus-ring inline-flex h-8 w-full max-w-[22rem] items-center justify-between gap-3 rounded-[8px] border border-line bg-surface px-2.5 text-[13px] text-faint shadow-[0_1px_2px_rgba(24,18,31,0.03)] transition-colors hover:border-line-strong hover:text-muted dark:shadow-none"
                        >
                            <span className="flex items-center gap-2">
                                <SearchIcon />
                                <span>Search docs...</span>
                            </span>
                            <kbd className="rounded border border-line bg-bg px-1.5 py-px font-mono text-[10px] font-medium text-faint">
                                {isMac ? '⌘K' : 'Ctrl K'}
                            </kbd>
                        </button>
                    </div>

                    <div className="flex items-center justify-end gap-2" inert={open}>
                        <button
                            type="button"
                            onClick={(event) => {
                                searchTriggerRef.current = event.currentTarget;
                                setSearchOpen(true);
                            }}
                            aria-label="Search documentation"
                            className="focus-ring inline-flex size-11 items-center justify-center rounded-[8px] border border-line bg-surface text-faint sm:hidden"
                        >
                            <SearchIcon />
                        </button>
                        {stored ? (
                            <Link
                                href={loginHref(nav)}
                                className="focus-ring inline-flex items-center gap-2 rounded-full border border-line bg-surface py-1 pr-3 pl-1"
                            >
                                <span className="inline-flex size-7 items-center justify-center rounded-full bg-foreground text-[11px] font-semibold text-ink">
                                    {tokenInitials(stored)}
                                </span>
                                <span className="hidden min-w-0 sm:block">
                                    <span className="block max-w-[10rem] truncate text-[12px] font-medium text-foreground">
                                        {tokenDisplayName(stored)}
                                    </span>
                                    <span className="block text-[11px] text-success">Token ready</span>
                                </span>
                            </Link>
                        ) : (
                            <Link
                                href={loginHref(nav)}
                                className="focus-ring inline-flex h-8 items-center rounded-[8px] bg-foreground px-3 text-[13px] font-medium text-ink"
                            >
                                Log in
                            </Link>
                        )}
                    </div>
                </div>
            </header>

            <div className="mx-auto w-full max-w-[1320px] px-4 sm:px-6 lg:px-10" inert={pageInert}>
                <div className="lg:grid lg:grid-cols-[240px_minmax(0,1fr)] lg:items-start lg:gap-12">
                    <aside className="sticky top-[60px] hidden h-[calc(100svh-60px)] self-start overflow-y-auto pt-9 pb-12 lg:block">
                        <DocsNav nav={nav} active={active} />
                    </aside>
                    <main className="min-w-0 py-8 pb-24 lg:pt-9 lg:pb-24">{children}</main>
                </div>
            </div>

            <NavDrawer open={open} onClose={close} nav={nav} active={active} menuButtonRef={menuRef} />
            <DocsSearch open={searchOpen} onClose={closeSearch} nav={nav} triggerRef={searchTriggerRef} />
        </div>
    );
}

function DocsSearch({
    open,
    onClose,
    nav,
    triggerRef,
}: {
    open: boolean;
    onClose: () => void;
    nav: DocsNavData;
    triggerRef: React.RefObject<HTMLButtonElement | null>;
}) {
    const [query, setQuery] = useState('');
    const [selectedIndex, setSelectedIndex] = useState(0);
    const inputRef = useRef<HTMLInputElement>(null);
    const listRef = useRef<HTMLUListElement>(null);

    const entries = useMemo<SearchEntry[]>(() => {
        const list: SearchEntry[] = [
            { id: 'overview', label: 'Overview', section: 'General', href: '/docs' },
            { id: 'auth', label: nav.authentication.label, section: 'Account', href: nav.authentication.href },
            ...nav.authentication.actions.map((action) => ({
                id: `auth:${action.id}`,
                label: action.summary,
                section: 'Authentication',
                href: action.href,
                method: action.method,
                path: action.path,
            })),
            { id: 'user', label: nav.user.label, section: 'Account', href: nav.user.href },
            ...nav.user.actions.map((action) => ({
                id: `user:${action.id}`,
                label: action.summary,
                section: 'User',
                href: action.href,
                method: action.method,
                path: action.path,
            })),
        ];

        for (const resource of nav.resources) {
            const listPath = resource.actions.find((action) => action.id === 'list')?.path ?? resource.actions[0]?.path;
            list.push({
                id: `resource:${resource.name}`,
                label: resource.label,
                section: 'Resources',
                href: resource.href,
                path: listPath,
            });
            for (const action of resource.actions) {
                list.push({
                    id: `resource:${resource.name}:${action.id}`,
                    label: action.summary,
                    section: resource.label,
                    href: action.href,
                    method: action.method,
                    path: action.path,
                });
            }
            for (const field of resource.fields ?? []) {
                list.push({
                    id: `field:${resource.name}:${field}`,
                    label: `${resource.label} · ${field}`,
                    section: 'Field',
                    href: `${resource.href}#${field}`,
                    path: `#${field}`,
                    keywords: `${resource.name} ${field} attribute field`,
                });
            }
        }

        list.push({ id: 'errors', label: 'Errors', section: 'Reference', href: '/docs/errors' });
        list.push(...ERROR_ENTRIES);
        return list;
    }, [nav]);

    const filtered = useMemo(() => {
        const q = query.trim().toLowerCase();
        if (!q) return entries.filter((entry) => entry.section !== 'Field').slice(0, 12);
        return entries
            .filter(
                (entry) =>
                    entry.label.toLowerCase().includes(q) ||
                    entry.section.toLowerCase().includes(q) ||
                    entry.path?.toLowerCase().includes(q) ||
                    entry.method?.toLowerCase().includes(q) ||
                    entry.keywords?.toLowerCase().includes(q),
            )
            .slice(0, 16);
    }, [entries, query]);

    useEffect(() => {
        if (!open) return;

        setQuery('');
        setSelectedIndex(0);
        const previousOverflow = document.body.style.overflow;
        document.body.style.overflow = 'hidden';
        const frame = window.requestAnimationFrame(() => inputRef.current?.focus());

        const onGlobalKey = (event: KeyboardEvent) => {
            if (event.key === 'Escape') {
                event.preventDefault();
                onClose();
            } else if (event.key === 'Tab') {
                event.preventDefault();
                inputRef.current?.focus();
            }
        };
        document.addEventListener('keydown', onGlobalKey);

        return () => {
            window.cancelAnimationFrame(frame);
            document.removeEventListener('keydown', onGlobalKey);
            document.body.style.overflow = previousOverflow;
            triggerRef.current?.focus();
        };
    }, [open, onClose, triggerRef]);

    useEffect(() => {
        setSelectedIndex(0);
    }, [query]);

    useEffect(() => {
        if (!open) return;
        const activeOption = listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]');
        activeOption?.scrollIntoView({ block: 'nearest' });
    }, [selectedIndex, open]);

    if (!open) return null;

    const navigate = (entry: SearchEntry) => {
        onClose();
        router.visit(entry.href);
    };

    const listboxId = 'docs-search-results';
    const activeOptionId = filtered[selectedIndex] ? `docs-search-opt-${selectedIndex}` : undefined;

    return (
        <div
            className="fixed inset-0 z-50 flex items-start justify-center bg-black/45 px-4 pt-[12vh] backdrop-blur-[2px]"
            onClick={onClose}
        >
            <div
                role="dialog"
                aria-modal="true"
                aria-label="Search documentation"
                className="w-full max-w-lg overflow-hidden rounded-[14px] border border-line bg-surface shadow-2xl"
                onClick={(event) => event.stopPropagation()}
            >
                <div className="flex items-center gap-2.5 border-b border-line px-3.5 py-3">
                    <SearchIcon />
                    <input
                        ref={inputRef}
                        type="text"
                        role="combobox"
                        aria-expanded="true"
                        aria-controls={listboxId}
                        aria-activedescendant={activeOptionId}
                        aria-autocomplete="list"
                        value={query}
                        onChange={(event) => setQuery(event.target.value)}
                        onKeyDown={(event) => {
                            if (event.key === 'ArrowDown') {
                                event.preventDefault();
                                setSelectedIndex((prev) => (filtered.length > 0 ? (prev + 1) % filtered.length : 0));
                            } else if (event.key === 'ArrowUp') {
                                event.preventDefault();
                                setSelectedIndex((prev) =>
                                    filtered.length > 0 ? (prev - 1 + filtered.length) % filtered.length : 0,
                                );
                            } else if (event.key === 'Enter' && filtered[selectedIndex]) {
                                event.preventDefault();
                                navigate(filtered[selectedIndex]);
                            }
                        }}
                        placeholder="Search resources, endpoints, fields, or error codes..."
                        className="w-full bg-transparent text-sm text-foreground outline-none placeholder:text-faint"
                    />
                    <kbd className="rounded border border-line bg-bg px-1.5 py-0.5 font-mono text-[10px] text-faint">
                        ESC
                    </kbd>
                </div>

                <ul ref={listRef} id={listboxId} role="listbox" className="max-h-80 overflow-y-auto p-1.5">
                    {filtered.length === 0 ? (
                        <li role="presentation" className="px-3 py-6 text-center text-sm text-muted">
                            No matching documentation entries.
                        </li>
                    ) : (
                        filtered.map((entry, index) => {
                            const selected = index === selectedIndex;
                            return (
                                <li
                                    key={entry.id}
                                    id={`docs-search-opt-${index}`}
                                    role="option"
                                    aria-selected={selected}
                                    tabIndex={-1}
                                    onMouseEnter={() => setSelectedIndex(index)}
                                    onClick={() => navigate(entry)}
                                    className={`flex cursor-pointer items-center gap-2.5 rounded-[8px] px-2.5 py-2 text-left text-sm transition-colors ${
                                        selected ? 'bg-foreground/8 text-foreground' : 'text-soft hover:bg-foreground/5'
                                    }`}
                                >
                                    <span className="flex w-[62px] shrink-0 items-center">
                                        {entry.method ? (
                                            <MethodLabel method={entry.method} fixed />
                                        ) : (
                                            <span className="text-[11px] font-medium text-faint">{entry.section}</span>
                                        )}
                                    </span>
                                    <span className="flex min-w-0 flex-1 items-center gap-2">
                                        {selected && (
                                            <span
                                                aria-hidden="true"
                                                className="size-1.5 shrink-0 rounded-full bg-accent"
                                            />
                                        )}
                                        <span className="truncate font-medium">{entry.label}</span>
                                    </span>
                                    {entry.path && (
                                        <code className="max-w-[42%] shrink-0 truncate font-mono text-[11px] text-faint">
                                            {entry.path}
                                        </code>
                                    )}
                                </li>
                            );
                        })
                    )}
                </ul>
            </div>
        </div>
    );
}

function SearchIcon() {
    return (
        <svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true" className="shrink-0 text-faint">
            <circle cx="7" cy="7" r="4.8" stroke="currentColor" strokeWidth="1.5" />
            <path d="M10.8 10.8L14 14" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
        </svg>
    );
}

function MenuIcon({ open }: { open: boolean }) {
    return (
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true" className="text-foreground">
            {open ? (
                <path
                    d="M4 4l8 8M12 4l-8 8"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.5"
                    strokeLinecap="round"
                />
            ) : (
                <path
                    d="M2.5 4.5h11M2.5 8h11M2.5 11.5h11"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.5"
                    strokeLinecap="round"
                />
            )}
        </svg>
    );
}
