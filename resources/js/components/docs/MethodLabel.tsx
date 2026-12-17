const tone: Record<string, string> = {
    GET: 'bg-foreground/8 text-foreground',
    POST: 'bg-badge-post/12 text-badge-post',
    PUT: 'bg-foreground/8 text-soft',
    PATCH: 'bg-foreground/8 text-soft',
    DELETE: 'bg-badge-danger/12 text-badge-danger',
};

export function MethodLabel({ method }: { method: string }) {
    const normalized = method.toUpperCase();

    return (
        <span
            className={`inline-flex items-center rounded px-1.5 py-0.5 font-mono text-[11px] font-semibold tracking-[0.06em] ${tone[normalized] ?? 'bg-foreground/8 text-foreground'}`}
        >
            {normalized}
        </span>
    );
}
