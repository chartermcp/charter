import { ConsoleButton } from './ConsoleButton';

interface Props {
    page: number;
    perPage: number;
    total: number;
    lastPage: number;
    noun?: string;
    onPageChange: (page: number) => void;
    onPerPageChange?: (perPage: number) => void;
    perPageOptions?: number[];
}

export function PaginationFooter({
    page,
    perPage,
    total,
    lastPage,
    noun = 'items',
    onPageChange,
    onPerPageChange,
    perPageOptions = [25, 50, 100],
}: Props) {
    const start = total === 0 ? 0 : (page - 1) * perPage + 1;
    const end = Math.min(page * perPage, total);

    return (
        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-line px-4 py-3 text-[13px] text-muted">
            <div className="flex items-center gap-3">
                <span>{total === 0 ? `No ${noun}` : `Showing ${start}–${end} of ${total} ${noun}`}</span>
                {onPerPageChange && (
                    <label className="inline-flex items-center gap-1.5 text-[12.5px] text-faint">
                        <span>Per page</span>
                        <select
                            value={perPage}
                            onChange={(event) => onPerPageChange(Number(event.target.value))}
                            className="focus-ring rounded-[7px] border border-line bg-input-bg px-2 py-1 text-[12.5px] text-foreground"
                        >
                            {perPageOptions.map((option) => (
                                <option key={option} value={option}>
                                    {option}
                                </option>
                            ))}
                        </select>
                    </label>
                )}
            </div>

            <div className="flex items-center gap-2">
                <span className="font-mono text-[12px] text-faint">
                    Page {page} of {Math.max(1, lastPage)}
                </span>
                <ConsoleButton
                    variant="secondary"
                    size="sm"
                    disabled={page <= 1}
                    onClick={() => onPageChange(page - 1)}
                >
                    Previous
                </ConsoleButton>
                <ConsoleButton
                    variant="secondary"
                    size="sm"
                    disabled={page >= lastPage}
                    onClick={() => onPageChange(page + 1)}
                >
                    Next
                </ConsoleButton>
            </div>
        </div>
    );
}
