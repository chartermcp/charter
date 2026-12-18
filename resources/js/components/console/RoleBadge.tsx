interface Props {
    role: string;
    isAdmin?: boolean;
    className?: string;
}

export function RoleBadge({ role, isAdmin = false, className = '' }: Props) {
    const highlighted = isAdmin || role === 'admin';

    return (
        <span
            className={`inline-flex items-center rounded-[6px] border px-2 py-0.5 font-mono text-[11.5px] font-medium ${
                highlighted
                    ? 'border-accent/35 bg-accent/10 text-accent-text'
                    : 'border-line bg-surface-subtle text-soft'
            } ${className}`}
        >
            {role}
        </span>
    );
}
