import type { SelectHTMLAttributes } from 'react';

import { ChevronDownIcon } from '../console/icons';

/** A native select drawn with the console's own chevron. */
export function Select({ className = '', children, ...rest }: SelectHTMLAttributes<HTMLSelectElement>) {
    return (
        <span className="relative block min-w-0">
            <select
                {...rest}
                className={`focus-ring peer h-9 w-full appearance-none truncate rounded-[9px] border border-line-strong bg-input-bg pr-8 text-foreground disabled:cursor-not-allowed disabled:opacity-50 ${className}`}
            >
                {children}
            </select>
            <ChevronDownIcon
                aria-hidden
                className="pointer-events-none absolute top-1/2 right-2.5 size-3 -translate-y-1/2 text-faint peer-disabled:opacity-50"
            />
        </span>
    );
}
