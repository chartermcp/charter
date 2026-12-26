import { MAX_LIST_FILTERS } from './docsMeta';
import type { TryItFilterValue, TryItListState } from './tryItRequest';
import type { DocsListFilter } from './types';

const inputClass =
    'focus-ring h-10 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13px] text-foreground';

const NULL_OPERATORS = new Set(['is_null', 'is_not_null']);

export function TryItFilters({
    filters,
    sortable,
    state,
    onChange,
}: {
    filters: DocsListFilter[];
    sortable: string[];
    state: TryItListState;
    onChange: (state: TryItListState) => void;
}) {
    const updateFilter = (index: number, patch: Partial<TryItFilterValue>) => {
        onChange({
            ...state,
            filters: state.filters.map((filter, current) => (current === index ? { ...filter, ...patch } : filter)),
        });
    };

    return (
        <div className="space-y-4">
            <div className="grid gap-3 sm:grid-cols-3">
                <label className="block space-y-1.5">
                    <span className="font-mono text-[12px] text-muted">_limit</span>
                    <input
                        value={state.limit}
                        onChange={(event) => onChange({ ...state, limit: event.target.value })}
                        className={inputClass}
                        inputMode="numeric"
                    />
                </label>
                <label className="block space-y-1.5">
                    <span className="font-mono text-[12px] text-muted">_offset</span>
                    <input
                        value={state.offset}
                        onChange={(event) => onChange({ ...state, offset: event.target.value })}
                        className={inputClass}
                        inputMode="numeric"
                    />
                </label>
                <label className="block space-y-1.5">
                    <span className="font-mono text-[12px] text-muted">_sort</span>
                    <select
                        value={state.sort}
                        onChange={(event) => onChange({ ...state, sort: event.target.value })}
                        className={inputClass}
                    >
                        <option value="">Default</option>
                        {sortable.map((field) => (
                            <option key={field} value={field}>
                                {field}
                            </option>
                        ))}
                        {sortable.map((field) => (
                            <option key={`-${field}`} value={`-${field}`}>
                                -{field}
                            </option>
                        ))}
                    </select>
                </label>
            </div>

            <div className="space-y-2">
                <div className="flex items-center justify-between gap-3">
                    <p className="text-[13px] font-medium text-foreground">Filters</p>
                    <p className="font-mono text-[11px] text-faint">
                        {state.filters.length} of {MAX_LIST_FILTERS}
                    </p>
                </div>
                {state.filters.length === 0 && (
                    <p className="text-[13px] text-muted">No filters. The list returns the first page.</p>
                )}
                {state.filters.map((filter, index) => {
                    const meta = filters.find((item) => item.field === filter.field) ?? filters[0];
                    const operators = meta?.operators ?? ['eq'];
                    const hideValue = NULL_OPERATORS.has(filter.operator);
                    return (
                        <div key={`${filter.field}-${index}`} className="grid gap-2 sm:grid-cols-[1fr_1fr_1fr_auto]">
                            <select
                                value={filter.field}
                                onChange={(event) => {
                                    const next = filters.find((item) => item.field === event.target.value);
                                    updateFilter(index, {
                                        field: event.target.value,
                                        operator: next?.operators[0] ?? 'eq',
                                        value: '',
                                    });
                                }}
                                className={inputClass}
                            >
                                {filters.map((item) => (
                                    <option key={item.field} value={item.field}>
                                        {item.field}
                                    </option>
                                ))}
                            </select>
                            <select
                                value={filter.operator}
                                onChange={(event) => updateFilter(index, { operator: event.target.value })}
                                className={inputClass}
                            >
                                {operators.map((operator) => (
                                    <option key={operator} value={operator}>
                                        {operator}
                                    </option>
                                ))}
                            </select>
                            {hideValue ? (
                                <span className="flex h-10 items-center text-[12px] text-faint">No value</span>
                            ) : meta?.enumValues.length ? (
                                <select
                                    value={filter.value}
                                    onChange={(event) => updateFilter(index, { value: event.target.value })}
                                    className={inputClass}
                                >
                                    <option value="">Value</option>
                                    {meta.enumValues.map((option) => (
                                        <option key={option} value={option}>
                                            {option}
                                        </option>
                                    ))}
                                </select>
                            ) : (
                                <input
                                    value={filter.value}
                                    onChange={(event) => updateFilter(index, { value: event.target.value })}
                                    placeholder={
                                        filter.operator === 'in' || filter.operator === 'nin' ? 'a, b, c' : 'Value'
                                    }
                                    className={inputClass}
                                />
                            )}
                            <button
                                type="button"
                                onClick={() =>
                                    onChange({
                                        ...state,
                                        filters: state.filters.filter((_, current) => current !== index),
                                    })
                                }
                                className="focus-ring h-10 rounded-[9px] px-2 text-[12px] font-medium text-muted hover:text-foreground"
                            >
                                Remove
                            </button>
                        </div>
                    );
                })}
                <button
                    type="button"
                    disabled={filters.length === 0 || state.filters.length >= MAX_LIST_FILTERS}
                    onClick={() => {
                        const first = filters[0];
                        if (!first) return;
                        onChange({
                            ...state,
                            filters: [
                                ...state.filters,
                                { field: first.field, operator: first.operators[0] ?? 'eq', value: '' },
                            ],
                        });
                    }}
                    className="focus-ring text-[13px] font-medium text-accent-text disabled:text-faint"
                >
                    Add filter
                </button>
            </div>
        </div>
    );
}
