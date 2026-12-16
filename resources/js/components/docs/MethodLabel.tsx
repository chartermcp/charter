const tone: Record<string, string> = {
    GET: 'bg-foreground/8 text-foreground',
    POST: 'bg-accent/12 text-accent-text',
    PUT: 'bg-foreground/8 text-soft',
    PATCH: 'bg-foreground/8 text-soft',
    DELETE: 'bg-danger/12 text-danger',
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
