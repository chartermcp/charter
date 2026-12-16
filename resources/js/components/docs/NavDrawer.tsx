import { useEffect, useRef } from 'react';

import { DocsNav } from './DocsNav';
import type { DocsActive, DocsNav as DocsNavData } from './types';

export function NavDrawer({
    open,
    onClose,
    nav,
    active,
}: {
    open: boolean;
    onClose: () => void;
    nav: DocsNavData;
    active: DocsActive;
}) {
    const panelRef = useRef<HTMLDivElement>(null);

    useEffect(() => {
        if (!open) return;

        const previousFocus = document.activeElement;
        const previousOverflow = document.body.style.overflow;
        panelRef.current?.querySelector<HTMLElement>('a')?.focus();
        document.body.style.overflow = 'hidden';

        const onKey = (event: KeyboardEvent) => {
            if (event.key !== 'Escape') return;
            event.preventDefault();
            onClose();
        };
        const desktop = window.matchMedia('(min-width: 1024px)');
        const onDesktop = () => {
            if (desktop.matches) onClose();
        };

        document.addEventListener('keydown', onKey);
        desktop.addEventListener('change', onDesktop);
        return () => {
            document.removeEventListener('keydown', onKey);
            desktop.removeEventListener('change', onDesktop);
            document.body.style.overflow = previousOverflow;
            if (previousFocus instanceof HTMLElement) previousFocus.focus();
        };
    }, [open, onClose]);

    if (!open) return null;

    return (
        <div className="fixed inset-x-0 top-14 bottom-0 z-40 lg:hidden">
            <div className="absolute inset-0 bg-black/40" onClick={onClose} />
            <div
                ref={panelRef}
                id="docs-nav"
                role="dialog"
                aria-modal="true"
                aria-label="Documentation"
                className="relative z-10 flex h-full w-[min(100%,20rem)] flex-col overflow-y-auto bg-bg"
            >
                <DocsNav nav={nav} active={active} onNavigate={onClose} />
            </div>
        </div>
    );
}
