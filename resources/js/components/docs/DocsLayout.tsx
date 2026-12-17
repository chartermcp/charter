import { useCallback, useRef, useState, type ReactNode } from 'react';
import { Head } from '@inertiajs/react';

import { BrandMark } from '../ui';
import { DocsNav } from './DocsNav';
import { NavDrawer } from './NavDrawer';
import type { DocsActive, DocsNav as DocsNavData } from './types';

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
    const close = useCallback(() => setOpen(false), []);
    const menuRef = useRef<HTMLButtonElement>(null);
    const spec = nav.spec;

    return (
        <div className="min-h-svh overflow-x-clip bg-bg text-foreground">
            <Head title={`${title} — Charter docs`} />
            <div className="px-4 py-2 sm:px-6 lg:px-8">
                <div className="mx-auto w-full max-w-[1320px]">
                    <header className="sticky top-0 z-30 flex h-14 items-center gap-3 bg-bg">
                        <button
                            ref={menuRef}
                            type="button"
                            className="focus-ring inline-flex size-11 shrink-0 items-center justify-center rounded-[10px] hover:bg-surface lg:hidden"
                            aria-expanded={open}
                            aria-controls="docs-nav"
                            aria-label={open ? 'Close navigation' : 'Open navigation'}
                            onClick={() => setOpen((value) => !value)}
                        >
                            <MenuIcon open={open} />
                        </button>
                        <div className="flex min-w-0 flex-1 items-center gap-3" inert={open}>
                            <div className="flex min-w-0 items-center gap-2.5">
                                <BrandMark className="size-8" />
                                <span className="text-[15px] font-semibold tracking-[-0.2px]">Docs</span>
                            </div>
                            {spec && (
                                <div className="ml-auto flex shrink-0 items-center gap-4">
                                    <a
                                        href={spec.json}
                                        className="focus-ring text-sm whitespace-nowrap text-muted underline decoration-line-strong underline-offset-4 hover:text-foreground hover:decoration-foreground"
                                    >
                                        openapi.json
                                    </a>
                                    <a
                                        href={spec.yaml}
                                        className="focus-ring text-sm whitespace-nowrap text-muted underline decoration-line-strong underline-offset-4 hover:text-foreground hover:decoration-foreground"
                                    >
                                        openapi.yaml
                                    </a>
                                </div>
                            )}
                        </div>
                    </header>

                    <div
                        className="lg:mt-2 lg:grid lg:grid-cols-[fit-content(14rem)_minmax(0,1fr)] lg:items-start lg:gap-10"
                        inert={open}
                    >
                        <aside className="sticky top-14 hidden h-[calc(100svh-3.5rem)] self-start overflow-y-auto lg:block">
                            <DocsNav nav={nav} active={active} />
                        </aside>
                        <main className="min-w-0 py-8 pb-24 lg:py-4">{children}</main>
                    </div>
                </div>
            </div>

            <NavDrawer open={open} onClose={close} nav={nav} active={active} menuButtonRef={menuRef} />
        </div>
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
