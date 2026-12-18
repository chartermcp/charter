import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { ChevronRightIcon } from './icons';

export interface BreadcrumbItem {
    label: string;
    href?: string;
    mono?: boolean;
}

interface Props {
    breadcrumbs: BreadcrumbItem[];
    badge?: ReactNode;
    actions?: ReactNode;
}

export function ConsoleTopBar({ breadcrumbs, badge, actions }: Props) {
    return (
        <header className="sticky top-0 z-20 flex h-14 shrink-0 items-center justify-between gap-4 border-b border-line bg-bg/90 px-6 backdrop-blur-sm">
            <div className="flex min-w-0 items-center gap-2.5">
                <nav aria-label="Breadcrumb" className="flex min-w-0 items-center gap-1.5 text-[13px]">
                    {breadcrumbs.map((crumb, index) => {
                        const isLast = index === breadcrumbs.length - 1;
                        const labelClasses = `${crumb.mono ? 'font-mono text-[12.5px]' : ''} ${
                            isLast ? 'font-medium text-foreground' : 'text-muted hover:text-foreground'
                        }`;

                        return (
                            <span key={`${crumb.label}-${index}`} className="flex min-w-0 items-center gap-1.5">
                                {index > 0 && <ChevronRightIcon className="size-3.5 shrink-0 text-faint" />}
                                {crumb.href && !isLast ? (
                                    <Link href={crumb.href} className={`focus-ring truncate rounded ${labelClasses}`}>
                                        {crumb.label}
                                    </Link>
                                ) : (
                                    <span className={`truncate ${labelClasses}`}>{crumb.label}</span>
                                )}
                            </span>
                        );
                    })}
                </nav>
                {badge && <div className="hidden shrink-0 sm:flex">{badge}</div>}
            </div>

            {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
        </header>
    );
}
