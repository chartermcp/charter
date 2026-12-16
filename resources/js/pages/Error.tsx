interface Props {
    error: {
        status: number;
        message: string;
    };
}

export default function Error({ error }: Props) {
    return (
        <div className="flex min-h-svh items-center justify-center px-6">
            <main className="flex items-center gap-4 text-muted">
                <span className="border-r border-line pr-4 text-lg font-semibold text-foreground">{error.status}</span>
                <p className="text-sm">{error.message}</p>
            </main>
        </div>
    );
}
