import { useEffect, useRef, type RefObject } from 'react';

import { DocsNav } from './DocsNav';
import type { DocsActive, DocsNav as DocsNavData } from './types';

const FOCUSABLE = 'a[href], button:not([disabled]), input, textarea, select, [tabindex]:not([tabindex="-1"])';

export function NavDrawer({
    open,
    onClose,
    nav,
    active,
    menuButtonRef,
}: {
    open: boolean;
    onClose: () => void;
    nav: DocsNavData;
    active: DocsActive;
    menuButtonRef: RefObject<HTMLButtonElement | null>;
}) {
    const panelRef = useRef<HTMLDivElement>(null);

    useEffect(() => {
        if (!open) return;

        const previousFocus = document.activeElement;
        const previousOverflow = document.body.style.overflow;
        panelRef.current?.querySelector<HTMLElement>('a')?.focus();
        document.body.style.overflow = 'hidden';

        const cycle = () => {
            const menu = menuButtonRef.current;
            const panel = panelRef.current;
            if (!panel) return menu ? [menu] : [];
            const inside = [...panel.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((element) => element.tabIndex !== -1);
            return menu ? [menu, ...inside] : inside;
        };

        const onKey = (event: KeyboardEvent) => {
            if (event.key === 'Escape') {
                event.preventDefault();
                onClose();
                return;
            }
            if (event.key !== 'Tab') return;

            const items = cycle();
            if (items.length === 0) return;
            const first = items[0];
            const last = items[items.length - 1];
            const activeElement = document.activeElement;

            if (event.shiftKey && activeElement === first) {
                event.preventDefault();
                last?.focus();
            } else if (!event.shiftKey && activeElement === last) {
                event.preventDefault();
                first?.focus();
            }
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
    }, [open, onClose, menuButtonRef]);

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
