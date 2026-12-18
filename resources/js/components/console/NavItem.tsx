import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

interface Props {
    href: string;
    label: string;
    icon: ReactNode;
    active?: boolean;
    collapsed?: boolean;
    badge?: ReactNode;
    external?: boolean;
}

export function NavItem({ href, label, icon, active = false, collapsed = false, badge, external = false }: Props) {
    const classes = `focus-ring group flex items-center rounded-[8px] text-[13px] transition-colors ${
        collapsed ? 'mx-auto size-9 justify-center' : 'gap-2.5 px-2.5 py-1.5'
    } ${
        active
            ? 'bg-surface font-medium text-foreground'
            : 'font-normal text-muted hover:bg-surface/60 hover:text-foreground'
    }`;

    const content = (
        <>
            <span className={`shrink-0 ${active ? 'text-foreground' : 'text-faint group-hover:text-foreground'}`}>
                {icon}
            </span>
            {!collapsed && <span className="min-w-0 flex-1 truncate">{label}</span>}
            {!collapsed && badge}
        </>
    );

    if (external) {
        return (
            <a
                href={href}
                target="_blank"
                rel="noopener noreferrer"
                title={collapsed ? label : undefined}
                className={classes}
            >
                {content}
            </a>
        );
    }

    return (
        <Link href={href} title={collapsed ? label : undefined} className={classes}>
            {content}
        </Link>
    );
}
