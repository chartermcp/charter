import { Link } from '@inertiajs/react';
import { StatusPill } from '../StatusPill';
import type { StatusTone } from '../StatusPill';

interface Props {
    title: string;
    status: {
        label: string;
        tone: StatusTone;
    };
    summary: string;
    meta: string;
    action: {
        label: string;
        href: string;
        external?: boolean;
    };
}

export function SystemPostureCard({ title, status, summary, meta, action }: Props) {
    const linkClass = 'focus-ring shrink-0 rounded text-[12px] font-medium text-accent-text hover:underline';

    return (
        <section className="flex flex-col justify-between gap-3 rounded-xl border border-line bg-surface p-4 shadow-[0_1px_2px_rgba(0,0,0,0.03)]">
            <div className="space-y-1.5">
                <div className="flex items-center justify-between gap-2">
                    <h3 className="text-[13px] font-semibold tracking-[-0.01em] text-foreground">{title}</h3>
                    <StatusPill label={status.label} tone={status.tone} />
                </div>
                <p className="text-[12px] leading-[1.45] text-muted">{summary}</p>
            </div>

            <div className="flex items-center justify-between gap-3 border-t border-line/70 pt-2.5">
                <span className="truncate font-mono text-[11px] text-soft">{meta}</span>
                {action.external ? (
                    <a href={action.href} target="_blank" rel="noopener noreferrer" className={linkClass}>
                        {action.label}
                    </a>
                ) : (
                    <Link href={action.href} className={linkClass}>
                        {action.label}
                    </Link>
                )}
            </div>
        </section>
    );
}
