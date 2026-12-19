import type { ReactNode } from 'react';

interface Props {
    title: string;
    monoTitle?: boolean;
    badges?: ReactNode;
    subtitle?: ReactNode;
    actions?: ReactNode;
}

export function PageHeader({ title, monoTitle = false, badges, subtitle, actions }: Props) {
    return (
        <div className="flex flex-wrap items-start justify-between gap-4">
            <div className="min-w-0 space-y-1.5">
                <div className="flex flex-wrap items-center gap-2.5">
                    <h1
                        className={`text-[22px] font-semibold tracking-[-0.02em] text-foreground ${
                            monoTitle ? 'font-mono text-[20px]' : ''
                        }`}
                    >
                        {title}
                    </h1>
                    {badges && <div className="flex flex-wrap items-center gap-2">{badges}</div>}
                </div>
                {subtitle && <div className="text-[13.5px] leading-relaxed text-muted">{subtitle}</div>}
            </div>
            {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
        </div>
    );
}
