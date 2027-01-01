import { router, usePage } from '@inertiajs/react';
import { useEffect, useMemo, useRef, useState } from 'react';

import type { SharedPageProps } from '../../types/console';
import { formatResourceName } from './format';
import { SearchIcon } from './icons';

interface PaletteItem {
    id: string;
    label: string;
    section: string;
    hint?: string;
    href: string;
    external?: boolean;
}

interface Props {
    open: boolean;
    onClose: () => void;
}

export function CommandPalette({ open, onClose }: Props) {
    const { props } = usePage<SharedPageProps>();
    const consoleProps = props.console;
    const [query, setQuery] = useState('');
    const [selectedIndex, setSelectedIndex] = useState(0);
    const inputRef = useRef<HTMLInputElement>(null);

    const items = useMemo<PaletteItem[]>(() => {
        const list: PaletteItem[] = [
            {
                id: 'overview',
                label: 'Overview',
                section: 'Console',
                hint: 'Resources & connections',
                href: '/console',
            },
        ];

        if (consoleProps) {
            for (const resource of consoleProps.resources) {
                const displayName = formatResourceName(resource.name);
                list.push({
                    id: `resource-records-${resource.name}`,
                    label: displayName,
                    section: 'Resources · Records',
                    hint: resource.readOnly ? 'Read-only' : `/v1/${resource.name}`,
                    href: `/console/resources/${encodeURIComponent(resource.name)}/records`,
                });
                list.push({
                    id: `resource-schema-${resource.name}`,
                    label: `${displayName} schema`,
                    section: 'Resources · Schema',
                    hint: 'Fields & bindings',
                    href: `/console/resources/${encodeURIComponent(resource.name)}`,
                });
            }
        }

        list.push(
            { id: 'fields', label: 'Fields', section: 'Content & Schema', href: '/console/fields' },
            {
                id: 'permissions',
                label: 'Roles & Permissions',
                section: 'Access Control',
                href: '/console/permissions',
            },
            { id: 'users', label: 'Users', section: 'Access Control', href: '/console/users' },
            { id: 'tokens', label: 'API Tokens', section: 'Access Control', href: '/console/tokens' },
            { id: 'webhooks', label: 'Webhooks', section: 'System', href: '/console/webhooks' },
            { id: 'ledger', label: 'Audit Ledger', section: 'System', href: '/console/ledger' },
            { id: 'assistant', label: 'Assistant', section: 'System', href: '/console/assistant' },
            {
                id: 'assistant-settings',
                label: 'Assistant settings',
                section: 'System',
                hint: 'Provider keys',
                href: '/console/assistant/settings',
            },
            {
                id: 'assistant-metrics',
                label: 'Assistant metrics',
                section: 'System',
                hint: 'Usage & latency',
                href: '/console/assistant/metrics',
            },
            { id: 'config', label: 'charter.toml', section: 'System', href: '/console/config' },
            {
                id: 'profile',
                label: 'Profile',
                section: 'Account',
                hint: 'Tokens & security',
                href: '/console/profile',
            },
        );

        if (consoleProps?.docsEnabled) {
            list.push({
                id: 'docs',
                label: 'API Docs',
                section: 'System',
                hint: 'Opens in new tab',
                href: '/docs',
                external: true,
            });
        }

        return list;
    }, [consoleProps]);

    const filtered = useMemo(() => {
        const normalized = query.trim().toLowerCase();
        if (!normalized) {
            return items;
        }
        return items.filter(
            (item) =>
                item.label.toLowerCase().includes(normalized) ||
                item.section.toLowerCase().includes(normalized) ||
                (item.hint && item.hint.toLowerCase().includes(normalized)),
        );
    }, [items, query]);

    useEffect(() => {
        if (open) {
            setQuery('');
            setSelectedIndex(0);
            requestAnimationFrame(() => inputRef.current?.focus());
        }
    }, [open]);

    useEffect(() => {
        setSelectedIndex(0);
    }, [query]);

    if (!open) {
        return null;
    }

    const selectItem = (item: PaletteItem) => {
        onClose();
        if (item.external) {
            window.open(item.href, '_blank', 'noopener,noreferrer');
        } else {
            router.visit(item.href);
        }
    };

    const handleKeyDown = (event: React.KeyboardEvent) => {
        if (event.key === 'Escape') {
            event.preventDefault();
            onClose();
        } else if (event.key === 'ArrowDown') {
            event.preventDefault();
            setSelectedIndex((prev) => (filtered.length === 0 ? 0 : (prev + 1) % filtered.length));
        } else if (event.key === 'ArrowUp') {
            event.preventDefault();
            setSelectedIndex((prev) => (filtered.length === 0 ? 0 : (prev - 1 + filtered.length) % filtered.length));
        } else if (event.key === 'Enter' && filtered[selectedIndex]) {
            event.preventDefault();
            selectItem(filtered[selectedIndex]);
        }
    };

    return (
        <div
            role="dialog"
            aria-modal="true"
            aria-label="Quick jump"
            onKeyDown={handleKeyDown}
            className="fixed inset-0 z-50 flex items-start justify-center px-4 pt-[14vh]"
        >
            <div
                aria-hidden
                onClick={onClose}
                className="absolute inset-0 bg-[#18121f]/30 backdrop-blur-[2px] dark:bg-black/60"
            />

            <div className="relative z-10 w-full max-w-[520px] overflow-hidden rounded-[14px] border border-line bg-surface shadow-[0_24px_64px_rgba(0,0,0,0.28)]">
                <div className="flex items-center gap-2.5 border-b border-line px-4 py-3">
                    <SearchIcon className="size-4 shrink-0 text-faint" />
                    <input
                        ref={inputRef}
                        type="text"
                        value={query}
                        onChange={(event) => setQuery(event.target.value)}
                        placeholder="Jump to a resource, records, role, or system page..."
                        className="w-full bg-transparent text-[14px] text-foreground placeholder:text-faint focus:outline-none"
                    />
                    <kbd className="rounded border border-line bg-surface-subtle px-1.5 py-0.5 font-mono text-[10px] text-faint">
                        ESC
                    </kbd>
                </div>

                <div className="max-h-[340px] overflow-y-auto p-1.5">
                    {filtered.length === 0 ? (
                        <p className="px-3 py-8 text-center text-[13px] text-muted">No matching destinations.</p>
                    ) : (
                        filtered.map((item, index) => {
                            const active = index === selectedIndex;
                            return (
                                <button
                                    key={item.id}
                                    type="button"
                                    onMouseEnter={() => setSelectedIndex(index)}
                                    onClick={() => selectItem(item)}
                                    className={`flex w-full items-center justify-between gap-3 rounded-[8px] px-3 py-2 text-left text-[13.5px] transition-colors ${
                                        active
                                            ? 'bg-surface-subtle text-foreground'
                                            : 'text-soft hover:bg-surface-subtle'
                                    }`}
                                >
                                    <div className="min-w-0">
                                        <span className="font-medium text-foreground">{item.label}</span>
                                        <span className="ml-2 text-[12px] text-faint">{item.section}</span>
                                    </div>
                                    {item.hint && (
                                        <span className="shrink-0 font-mono text-[11.5px] text-faint">{item.hint}</span>
                                    )}
                                </button>
                            );
                        })
                    )}
                </div>
            </div>
        </div>
    );
}
