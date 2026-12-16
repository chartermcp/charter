import type { InputHTMLAttributes, ReactNode } from 'react';

export function Shell({ children, className = '' }: { children: ReactNode; className?: string }) {
    return (
        <div className={`flex min-h-svh items-center justify-center px-4 py-10 ${className}`}>
            <div className="w-full max-w-md">{children}</div>
        </div>
    );
}

export function BrandMark({ className = 'size-11' }: { className?: string }) {
    return (
        <picture>
            <source media="(prefers-color-scheme: light)" srcSet="/brand/charter-mark-on-light.svg" />
            <img className={className} src="/brand/charter-mark-on-dark.svg" width={44} height={44} alt="" aria-hidden />
        </picture>
    );
}

export function Brand({ title = 'Charter' }: { title?: string }) {
    return (
        <div className="mb-8 flex flex-col items-center gap-2.5">
            <BrandMark />
            <p className="text-[23px] font-semibold tracking-[-0.4px] text-foreground">{title}</p>
        </div>
    );
}

export function Panel({ children, className = '' }: { children: ReactNode; className?: string }) {
    return (
        <div
            className={`rounded-[14px] border border-line bg-surface p-6 shadow-[0_1px_2px_color-mix(in_srgb,var(--ink)_4%,transparent)] ${className}`}
        >
            {children}
        </div>
    );
}

export function StatusBanner({ children }: { children: ReactNode }) {
    return (
        <p className="mb-4 rounded-[10px] border border-line bg-bg px-3 py-2 text-center text-sm text-soft">
            {children}
        </p>
    );
}

export function Field({
    label,
    error,
    ...props
}: {
    label: string;
    error?: string;
} & InputHTMLAttributes<HTMLInputElement>) {
    return (
        <label className="block space-y-1.5 text-sm">
            <span className="font-medium text-soft">{label}</span>
            <input
                {...props}
                className="w-full rounded-[10px] border border-line bg-bg px-3.5 py-2.5 text-[15px] text-foreground outline-none transition-[border-color,box-shadow] placeholder:text-faint focus:border-line-strong focus:shadow-[0_0_0_3px_var(--glow)]"
            />
            {error && <span className="block text-xs text-danger">{error}</span>}
        </label>
    );
}

export function PrimaryButton({
    children,
    className = '',
    ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement>) {
    return (
        <button
            {...props}
            className={`inline-flex w-full items-center justify-center rounded-[10px] bg-foreground px-4 py-2.5 text-[15px] font-medium text-ink transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-50 ${className}`}
        >
            {children}
        </button>
    );
}


