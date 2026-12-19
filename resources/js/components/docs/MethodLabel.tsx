const tone: Record<string, string> = {
    GET: 'bg-success/12 text-[#14532D] dark:text-success',
    POST: 'bg-badge-post/12 text-badge-post',
    PUT: 'bg-warning/14 text-[#9A3412] dark:text-warning',
    PATCH: 'bg-warning/14 text-[#9A3412] dark:text-warning',
    DELETE: 'bg-badge-danger/12 text-badge-danger',
};

export function MethodLabel({
    method,
    fixed = false,
}: {
    method: string;
    /** Reserve a uniform column width so GET and DELETE share a vertical lane. */
    fixed?: boolean;
}) {
    const normalized = method.toUpperCase();

    return (
        <span
            className={`inline-flex items-center justify-center rounded-[5px] px-[7px] py-[2px] font-mono text-[12px] leading-4 font-semibold tracking-[0.03em] ${fixed ? 'min-w-[3.75rem]' : ''} ${tone[normalized] ?? 'bg-foreground/8 text-foreground'}`}
        >
            {normalized}
        </span>
    );
}
