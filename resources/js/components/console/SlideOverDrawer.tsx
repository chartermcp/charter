import { type ReactNode, useEffect } from 'react';

import { useConsoleSidebar } from './SidebarContext';
import { XIcon } from './icons';

interface Props {
    open: boolean;
    onClose: () => void;
    title: string;
    monoTitle?: boolean;
    badge?: ReactNode;
    subtitle?: ReactNode;
    footer?: ReactNode;
    children: ReactNode;
}

export function SlideOverDrawer({ open, onClose, title, monoTitle = false, badge, subtitle, footer, children }: Props) {
    const { collapsed } = useConsoleSidebar();

    useEffect(() => {
        if (!open) {
            return;
        }

        const handleKeyDown = (event: KeyboardEvent) => {
            if (event.key === 'Escape') {
                onClose();
            }
        };

        window.addEventListener('keydown', handleKeyDown);
        return () => window.removeEventListener('keydown', handleKeyDown);
    }, [open, onClose]);

    if (!open) {
        return null;
    }

    return (
        <div
            role="dialog"
            aria-modal="true"
            aria-label={title}
            className={`fixed inset-y-0 right-0 z-40 flex justify-end p-4 transition-[left] duration-150 ${
                collapsed ? 'left-[64px]' : 'left-[248px]'
            }`}
        >
            {/* Workspace scrim leaving the sidebar unobstructed */}
            <div
                aria-hidden
                onClick={onClose}
                className="absolute inset-0 bg-[#18121f]/25 backdrop-blur-[1px] dark:bg-black/55"
            />

            {/* Floating 472px inset sheet */}
            <div className="relative z-10 flex h-full w-full max-w-[472px] flex-col overflow-hidden rounded-[14px] border border-line bg-surface shadow-[0_24px_64px_rgba(0,0,0,0.22)] dark:shadow-[0_24px_72px_rgba(0,0,0,0.65)]">
                {/* Header */}
                <div className="flex shrink-0 items-start justify-between gap-3 border-b border-line px-5 py-4">
                    <div className="min-w-0 space-y-1">
                        <div className="flex flex-wrap items-center gap-2">
                            <h2
                                className={`text-[16px] font-semibold tracking-[-0.015em] text-foreground ${
                                    monoTitle ? 'font-mono text-[15px]' : ''
                                }`}
                            >
                                {title}
                            </h2>
                            {badge}
                        </div>
                        {subtitle && <p className="text-[12.5px] leading-relaxed text-muted">{subtitle}</p>}
                    </div>
                    <button
                        type="button"
                        onClick={onClose}
                        aria-label="Close panel"
                        className="focus-ring flex size-7 shrink-0 items-center justify-center rounded-[7px] text-muted transition-colors hover:bg-surface-subtle hover:text-foreground"
                    >
                        <XIcon className="size-4" />
                    </button>
                </div>

                {/* Scrollable body */}
                <div className="flex-1 overflow-y-auto px-5 py-5">{children}</div>

                {/* Anchored footer */}
                {footer && (
                    <div className="flex shrink-0 items-center justify-between gap-3 border-t border-line bg-surface-subtle/60 px-5 py-3.5">
                        {footer}
                    </div>
                )}
            </div>
        </div>
    );
}
