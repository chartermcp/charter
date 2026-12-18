import type { ReactNode } from 'react';

interface Props {
    children: ReactNode;
    className?: string;
}

export function SegmentedControl({ children, className = '' }: Props) {
    return (
        <div
            role="tablist"
            className={`inline-flex items-center gap-0.5 rounded-[10px] border border-line bg-surface-subtle p-1 ${className}`}
        >
            {children}
        </div>
    );
}
