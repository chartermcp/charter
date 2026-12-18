import type { ButtonHTMLAttributes, ReactNode } from 'react';

export type ConsoleButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger';
export type ConsoleButtonSize = 'sm' | 'md';

interface Props extends ButtonHTMLAttributes<HTMLButtonElement> {
    variant?: ConsoleButtonVariant;
    size?: ConsoleButtonSize;
    processing?: boolean;
    children: ReactNode;
}

const VARIANT_CLASSES: Record<ConsoleButtonVariant, string> = {
    primary:
        'bg-foreground text-ink border border-transparent hover:bg-[var(--btn-primary-hover)] shadow-[0_1px_2px_rgba(0,0,0,0.08)]',
    secondary: 'bg-surface text-foreground border border-line hover:bg-surface-subtle hover:border-line-strong',
    ghost: 'bg-transparent text-muted border border-transparent hover:bg-surface-subtle hover:text-foreground',
    danger: 'bg-transparent text-danger border border-danger/35 hover:bg-danger/10 hover:border-danger/60',
};

const SIZE_CLASSES: Record<ConsoleButtonSize, string> = {
    sm: 'h-8 px-3 text-[13px] rounded-[8px] gap-1.5',
    md: 'h-9 px-3.5 text-[13.5px] rounded-[9px] gap-2',
};

export function ConsoleButton({
    variant = 'secondary',
    size = 'md',
    processing = false,
    disabled,
    type = 'button',
    className = '',
    children,
    ...rest
}: Props) {
    return (
        <button
            type={type}
            disabled={disabled || processing}
            className={`focus-ring inline-flex shrink-0 items-center justify-center font-medium transition-colors disabled:pointer-events-none disabled:opacity-50 ${VARIANT_CLASSES[variant]} ${SIZE_CLASSES[size]} ${className}`}
            {...rest}
        >
            {processing && (
                <span
                    aria-hidden
                    className="size-3.5 animate-spin rounded-full border-2 border-current border-t-transparent"
                />
            )}
            {children}
        </button>
    );
}
