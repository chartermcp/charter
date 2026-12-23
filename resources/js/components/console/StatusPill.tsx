export type StatusTone = 'enabled' | 'published' | 'invited' | 'readonly' | 'disabled' | 'warning' | 'neutral';

interface Props {
    label: string;
    tone?: StatusTone;
    dot?: boolean;
    className?: string;
}

const TONE_CLASSES: Record<StatusTone, string> = {
    enabled: 'border-success/25 bg-success/10 text-badge-success',
    published: 'border-success/25 bg-success/10 text-badge-success',
    invited: 'border-warning/30 bg-warning/10 text-badge-warning',
    warning: 'border-warning/30 bg-warning/10 text-badge-warning',
    readonly: 'border-line bg-surface-subtle text-muted',
    disabled: 'border-danger/30 bg-danger/10 text-danger',
    neutral: 'border-line bg-surface-subtle text-soft',
};

const DOT_CLASSES: Record<StatusTone, string> = {
    enabled: 'bg-success',
    published: 'bg-success',
    invited: 'bg-warning',
    warning: 'bg-warning',
    readonly: 'bg-muted',
    disabled: 'bg-danger',
    neutral: 'bg-muted',
};

export function StatusPill({ label, tone = 'neutral', dot = false, className = '' }: Props) {
    return (
        <span
            className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11.5px] font-medium leading-4 ${TONE_CLASSES[tone]} ${className}`}
        >
            {dot && <span aria-hidden className={`size-1.5 rounded-full ${DOT_CLASSES[tone]}`} />}
            {label}
        </span>
    );
}
