export function ReadOnlyBadge({ compact = false }: { compact?: boolean }) {
    if (compact) {
        return (
            <span
                aria-label="Read-only"
                title="Read-only"
                className="inline-flex shrink-0 items-center rounded bg-warning/14 px-1.5 py-px font-mono text-[10px] font-semibold text-[#9A3412] dark:text-warning"
            >
                RO
            </span>
        );
    }

    return (
        <span className="inline-flex shrink-0 items-center rounded-full bg-warning/14 px-2 py-0.5 text-[11px] font-semibold tracking-[0.03em] text-[#9A3412] uppercase dark:text-warning">
            Read-only
        </span>
    );
}
