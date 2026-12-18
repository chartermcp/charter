import { Link } from '@inertiajs/react';

interface Props {
    label: string;
    active: boolean;
    count?: number | string;
    href?: string;
    onClick?: () => void;
}

export function SegmentedTab({ label, active, count, href, onClick }: Props) {
    const classes = `focus-ring inline-flex items-center gap-1.5 rounded-[7px] px-3 py-1.5 text-[13px] font-medium transition-colors ${
        active
            ? 'bg-surface text-foreground shadow-[0_1px_2px_rgba(0,0,0,0.06)] ring-1 ring-line'
            : 'text-muted hover:text-foreground'
    }`;

    const content = (
        <>
            <span>{label}</span>
            {count !== undefined && (
                <span
                    className={`rounded-full px-1.5 py-0.2 font-mono text-[11px] ${
                        active ? 'bg-surface-subtle text-soft' : 'text-faint'
                    }`}
                >
                    {count}
                </span>
            )}
        </>
    );

    if (href) {
        return (
            <Link href={href} role="tab" aria-selected={active} className={classes}>
                {content}
            </Link>
        );
    }

    return (
        <button type="button" role="tab" aria-selected={active} onClick={onClick} className={classes}>
            {content}
        </button>
    );
}
