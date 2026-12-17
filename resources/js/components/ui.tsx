import type { InputHTMLAttributes, ReactNode } from 'react';

const SCENIC_PHOTO = '/brand/alpine-lake.jpeg';

export function Scenic({ children, className = '' }: { children: ReactNode; className?: string }) {
    return (
        <div className={`isolate relative min-h-svh ${className}`}>
            <div aria-hidden className="pointer-events-none fixed inset-0 -z-10 overflow-hidden">
                <div
                    className="absolute -inset-10 bg-cover bg-center blur-[10px]"
                    style={{ backgroundImage: `url('${SCENIC_PHOTO}')` }}
                />
                <div className="absolute inset-0 bg-bg opacity-60 mix-blend-color dark:opacity-100 dark:mix-blend-soft-light" />
            </div>
            {children}
        </div>
    );
}

export function Shell({ children, className = '' }: { children: ReactNode; className?: string }) {
    return (
        <Scenic className={`flex items-center justify-center px-4 py-10 ${className}`}>
            <div className="w-full max-w-md">{children}</div>
        </Scenic>
    );
}

export function BrandMark({ className = 'size-11' }: { className?: string }) {
    return (
        <picture>
            <source media="(prefers-color-scheme: light)" srcSet="/brand/charter-mark-on-light.svg" />
            <img className={className} src="/brand/charter-mark-on-dark.svg" width={44} height={44} alt="Charter" />
        </picture>
    );
}

export function Brand() {
    return (
        <div className="mb-8 flex justify-center">
            <BrandMark />
        </div>
    );
}

export function Panel({ children, className = '' }: { children: ReactNode; className?: string }) {
    return (
        <div
            className={`rounded-[14px] border border-line bg-surface p-6 shadow-[0_12px_40px_color-mix(in_srgb,#18121f_18%,transparent)] ${className}`}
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
    hint,
    invalid = false,
    ...props
}: {
    label: string;
    error?: string;
    hint?: string;
    invalid?: boolean;
} & InputHTMLAttributes<HTMLInputElement>) {
    const isInvalid = invalid || Boolean(error);
    const hintId = hint && props.name ? `${props.name}-hint` : undefined;

    return (
        <label className="block space-y-1.5 text-sm">
            <span className="font-medium text-soft">{label}</span>
            {hint && (
                <span id={hintId} className="block font-normal text-muted">
                    {hint}
                </span>
            )}
            <input
                {...props}
                aria-invalid={isInvalid || undefined}
                aria-describedby={hintId}
                className={`focus-ring w-full rounded-[10px] border bg-bg px-3.5 py-2.5 text-[15px] text-foreground placeholder:text-faint ${
                    isInvalid ? 'border-danger' : 'border-field-line'
                }`}
            />
            {error && <span className="block text-sm text-danger">{error}</span>}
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


