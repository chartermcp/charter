import { Link } from '@inertiajs/react';

import type { AttentionItem } from '../../../types/dashboard';

interface Props {
    items: AttentionItem[];
}

export function AttentionList({ items }: Props) {
    if (items.length === 0) {
        return null;
    }

    return (
        <section className="overflow-hidden rounded-[14px] border border-warning/35 bg-surface">
            <div className="border-b border-line px-5 py-3.5">
                <h2 className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">Needs attention</h2>
            </div>
            <ul className="divide-y divide-line">
                {items.map((item) => (
                    <li
                        key={`${item.kind}-${item.href}-${item.message}`}
                        className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1 px-5 py-3 text-[13px]"
                    >
                        <span className="flex min-w-0 items-center gap-2.5 text-foreground">
                            <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-warning" />
                            <span className="min-w-0 break-words">{item.message}</span>
                        </span>
                        <Link
                            href={item.href}
                            className="focus-ring shrink-0 rounded text-[12.5px] font-medium text-accent-text hover:underline"
                        >
                            {item.linkLabel}
                        </Link>
                    </li>
                ))}
            </ul>
        </section>
    );
}
