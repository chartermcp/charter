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
            const inside = [...panel.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(
                (element) => element.tabIndex !== -1,
            );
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

    const spec = nav.spec;

    return (
        <div className="fixed inset-x-0 top-[60px] bottom-0 z-40 lg:hidden">
            <div className="absolute inset-0 bg-black/40" onClick={onClose} />
            <div
                ref={panelRef}
                id="docs-nav"
                role="dialog"
                aria-modal="true"
                aria-label="Documentation"
                className="relative z-10 flex h-full w-[min(100%,20rem)] flex-col border-r border-line bg-bg"
            >
                <div className="flex-1 overflow-y-auto px-4 py-5">
                    <DocsNav nav={nav} active={active} onNavigate={onClose} inDrawer />
                </div>

                <div className="shrink-0 space-y-2 border-t border-line px-4 py-4">
                    {spec && (
                        <div className="flex flex-wrap gap-2">
                            <a
                                href={spec.json}
                                className="focus-ring inline-flex min-h-11 flex-1 items-center justify-center rounded-[8px] border border-line bg-surface px-3 font-mono text-[12px] font-medium text-muted transition-colors hover:border-line-strong hover:text-foreground"
                            >
                                openapi.json
                            </a>
                            <a
                                href={spec.yaml}
                                className="focus-ring inline-flex min-h-11 flex-1 items-center justify-center rounded-[8px] border border-line bg-surface px-3 font-mono text-[12px] font-medium text-muted transition-colors hover:border-line-strong hover:text-foreground"
                            >
                                openapi.yaml
                            </a>
                        </div>
                    )}
                    <a
                        href="/console"
                        className="focus-ring flex min-h-11 items-center justify-between rounded-[8px] px-2.5 text-[13px] font-medium text-muted transition-colors hover:bg-surface hover:text-foreground"
                    >
                        <span>Charter Console</span>
                        <span aria-hidden="true">↗</span>
                    </a>
                </div>
            </div>
        </div>
    );
}
