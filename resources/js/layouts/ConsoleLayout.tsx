import { Head, usePage } from '@inertiajs/react';
import { type ReactNode, useCallback, useEffect, useState } from 'react';

import { CommandPalette } from '../components/console/CommandPalette';
import { ConsoleSidebar } from '../components/console/ConsoleSidebar';
import { type BreadcrumbItem, ConsoleTopBar } from '../components/console/ConsoleTopBar';
import { SidebarContext } from '../components/console/SidebarContext';
import { AlertTriangleIcon, CheckIcon, PanelLeftIcon, XIcon } from '../components/console/icons';
import type { SharedPageProps } from '../types/console';

const LICENSE_NAG_FALLBACK = 'This public host needs a valid CHARTER_LICENSE.';

const SIDEBAR_STORAGE_KEY = 'charter.console.sidebarCollapsed';
const MOBILE_NAV_QUERY = '(max-width: 767px)';

interface Props {
    title: string;
    breadcrumbs: BreadcrumbItem[];
    topBarBadge?: ReactNode;
    topBarActions?: ReactNode;
    rightRail?: ReactNode;
    children: ReactNode;
}

function readDesktopCollapsed(): boolean {
    if (typeof window === 'undefined') {
        return false;
    }
    return window.localStorage.getItem(SIDEBAR_STORAGE_KEY) === 'true';
}

export function ConsoleLayout({ title, breadcrumbs, topBarBadge, topBarActions, rightRail, children }: Props) {
    const page = usePage<SharedPageProps>();
    const flash = page.flash as { toast?: unknown; error?: unknown } | undefined;
    const toastMessage = typeof flash?.toast === 'string' ? flash.toast : null;
    const errorMessage = typeof flash?.error === 'string' ? flash.error : null;
    const license = page.props.console?.license;
    const licenseNagMessage = license?.nag ? license.message?.trim() || LICENSE_NAG_FALLBACK : null;

    const [desktopCollapsed, setDesktopCollapsed] = useState<boolean>(readDesktopCollapsed);
    const [isMobile, setIsMobile] = useState(false);
    const [mobileNavOpen, setMobileNavOpen] = useState(false);
    const [paletteOpen, setPaletteOpen] = useState(false);
    const [dismissedToast, setDismissedToast] = useState<string | null>(null);

    const collapsed = isMobile ? !mobileNavOpen : desktopCollapsed;

    const toggle = useCallback(() => {
        if (isMobile) {
            setMobileNavOpen((previous) => !previous);
            return;
        }
        setDesktopCollapsed((previous) => {
            const next = !previous;
            if (typeof window !== 'undefined') {
                window.localStorage.setItem(SIDEBAR_STORAGE_KEY, String(next));
            }
            return next;
        });
    }, [isMobile]);

    const openCommandPalette = useCallback(() => setPaletteOpen(true), []);

    useEffect(() => {
        const media = window.matchMedia(MOBILE_NAV_QUERY);
        const sync = () => {
            setIsMobile(media.matches);
            if (!media.matches) {
                setMobileNavOpen(false);
            }
        };
        sync();
        media.addEventListener('change', sync);
        return () => media.removeEventListener('change', sync);
    }, []);

    useEffect(() => {
        setMobileNavOpen(false);
    }, [page.url]);

    useEffect(() => {
        if (!isMobile || !mobileNavOpen) {
            return;
        }
        const handleKeyDown = (event: KeyboardEvent) => {
            if (event.key === 'Escape') {
                setMobileNavOpen(false);
            }
        };
        window.addEventListener('keydown', handleKeyDown);
        return () => window.removeEventListener('keydown', handleKeyDown);
    }, [isMobile, mobileNavOpen]);

    useEffect(() => {
        setDismissedToast(null);
    }, [toastMessage, errorMessage]);

    useEffect(() => {
        const handleKeyDown = (event: KeyboardEvent) => {
            if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
                event.preventDefault();
                setPaletteOpen((previous) => !previous);
            }
        };

        window.addEventListener('keydown', handleKeyDown);
        return () => window.removeEventListener('keydown', handleKeyDown);
    }, []);

    const visibleToast = toastMessage && dismissedToast !== toastMessage ? toastMessage : null;
    const visibleError = errorMessage && dismissedToast !== errorMessage ? errorMessage : null;

    return (
        <SidebarContext.Provider value={{ collapsed, toggle, openCommandPalette }}>
            <Head title={`${title} — Charter Console`} />

            <div
                className="console-shell min-h-svh overflow-x-hidden bg-bg text-foreground"
                data-console-shell=""
                data-mobile-nav={isMobile && mobileNavOpen ? 'open' : 'closed'}
            >
                {isMobile && mobileNavOpen && (
                    <button
                        type="button"
                        aria-label="Close navigation"
                        className="fixed inset-0 z-20 bg-black/40"
                        onClick={() => setMobileNavOpen(false)}
                    />
                )}

                <ConsoleSidebar />

                {isMobile && !mobileNavOpen && (
                    <button
                        type="button"
                        aria-label="Open navigation"
                        aria-expanded={false}
                        onClick={() => setMobileNavOpen(true)}
                        className="console-mobile-nav-toggle focus-ring fixed top-3 left-3 z-40 flex size-8 items-center justify-center rounded-[8px] border border-line bg-surface text-muted shadow-xs hover:text-foreground"
                    >
                        <PanelLeftIcon className="size-4" />
                    </button>
                )}

                <div
                    className={`console-main flex min-h-svh min-w-0 flex-col transition-[padding-left] duration-150 ${
                        collapsed ? 'md:pl-[64px]' : 'md:pl-[248px]'
                    }`}
                >
                    <ConsoleTopBar breadcrumbs={breadcrumbs} badge={topBarBadge} actions={topBarActions} />

                    {licenseNagMessage && (
                        <div
                            role="status"
                            className="border-b border-warning/35 bg-warning/10 px-4 py-2.5 text-[13.5px] text-foreground md:px-6"
                        >
                            <div className="flex items-center gap-2">
                                <AlertTriangleIcon className="size-4 shrink-0 text-warning" />
                                <span>{licenseNagMessage}</span>
                            </div>
                        </div>
                    )}

                    {rightRail ? (
                        <div className="flex flex-1 flex-col lg:flex-row">
                            <main className="min-w-0 flex-1 px-4 py-7 md:px-6 lg:px-9">
                                <div className="mx-auto w-full max-w-[920px]">
                                    {visibleToast && (
                                        <div
                                            role="status"
                                            className="mb-5 flex items-center justify-between gap-3 rounded-[10px] border border-success/30 bg-success/10 px-4 py-2.5 text-[13.5px] text-foreground"
                                        >
                                            <span className="flex items-center gap-2">
                                                <CheckIcon className="size-4 shrink-0 text-success" />
                                                {visibleToast}
                                            </span>
                                            <button
                                                type="button"
                                                aria-label="Dismiss notification"
                                                onClick={() => setDismissedToast(visibleToast)}
                                                className="rounded p-0.5 text-muted hover:text-foreground"
                                            >
                                                <XIcon className="size-3.5" />
                                            </button>
                                        </div>
                                    )}

                                    {visibleError && (
                                        <div
                                            role="alert"
                                            className="mb-5 flex items-center justify-between gap-3 rounded-[10px] border border-danger/35 bg-danger/10 px-4 py-2.5 text-[13.5px] text-danger"
                                        >
                                            <span>{visibleError}</span>
                                            <button
                                                type="button"
                                                aria-label="Dismiss error"
                                                onClick={() => setDismissedToast(visibleError)}
                                                className="rounded p-0.5 text-danger/80 hover:text-danger"
                                            >
                                                <XIcon className="size-3.5" />
                                            </button>
                                        </div>
                                    )}

                                    {children}
                                </div>
                            </main>

                            <aside className="w-full shrink-0 border-t border-line bg-surface-subtle px-5 py-6 lg:w-[304px] lg:border-t-0 lg:border-l">
                                {rightRail}
                            </aside>
                        </div>
                    ) : (
                        <main className="mx-auto w-full min-w-0 max-w-[1240px] flex-1 px-4 py-7 md:px-6">
                            {visibleToast && (
                                <div
                                    role="status"
                                    className="mb-5 flex items-center justify-between gap-3 rounded-[10px] border border-success/30 bg-success/10 px-4 py-2.5 text-[13.5px] text-foreground"
                                >
                                    <span className="flex items-center gap-2">
                                        <CheckIcon className="size-4 shrink-0 text-success" />
                                        {visibleToast}
                                    </span>
                                    <button
                                        type="button"
                                        aria-label="Dismiss notification"
                                        onClick={() => setDismissedToast(visibleToast)}
                                        className="rounded p-0.5 text-muted hover:text-foreground"
                                    >
                                        <XIcon className="size-3.5" />
                                    </button>
                                </div>
                            )}

                            {visibleError && (
                                <div
                                    role="alert"
                                    className="mb-5 flex items-center justify-between gap-3 rounded-[10px] border border-danger/35 bg-danger/10 px-4 py-2.5 text-[13.5px] text-danger"
                                >
                                    <span>{visibleError}</span>
                                    <button
                                        type="button"
                                        aria-label="Dismiss error"
                                        onClick={() => setDismissedToast(visibleError)}
                                        className="rounded p-0.5 text-danger/80 hover:text-danger"
                                    >
                                        <XIcon className="size-3.5" />
                                    </button>
                                </div>
                            )}

                            {children}
                        </main>
                    )}
                </div>

                <CommandPalette open={paletteOpen} onClose={() => setPaletteOpen(false)} />
            </div>
        </SidebarContext.Provider>
    );
}
