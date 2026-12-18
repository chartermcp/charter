interface Props {
    name: string;
    size?: 'sm' | 'md';
    className?: string;
}

function initialsOf(name: string): string {
    const parts = name
        .trim()
        .split(/\s+/)
        .filter((part) => part.length > 0);
    if (parts.length === 0) {
        return '?';
    }
    if (parts.length === 1) {
        return parts[0].slice(0, 2).toUpperCase();
    }
    return `${parts[0][0]}${parts[parts.length - 1][0]}`.toUpperCase();
}

export function AvatarBadge({ name, size = 'md', className = '' }: Props) {
    const sizeClasses = size === 'sm' ? 'size-7 text-[11px]' : 'size-8 text-[12px]';

    return (
        <span
            aria-hidden
            className={`inline-flex shrink-0 items-center justify-center rounded-full border border-line bg-surface-subtle font-medium text-soft ${sizeClasses} ${className}`}
        >
            {initialsOf(name)}
        </span>
    );
}
