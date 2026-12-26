import { useEffect, useMemo, useState, type ReactNode } from 'react';

import type { DocsField } from './types';

const inputClass =
    'focus-ring h-10 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[14px] text-foreground placeholder:text-faint';

type RelationOption = { id: string; label: string };

export function TryItFields({
    fields,
    values,
    onChange,
    token,
    pathParams,
    pathNames,
    onPathChange,
}: {
    fields: DocsField[];
    values: Record<string, string>;
    onChange: (name: string, value: string) => void;
    token: string | null;
    pathParams: Record<string, string>;
    pathNames: string[];
    onPathChange: (name: string, value: string) => void;
}) {
    return (
        <div className="space-y-3">
            {pathNames.map((name) => (
                <FieldShell key={name} name={name} required hint={name === 'id' ? 'uuid' : 'path'}>
                    <input
                        id={`try-path-${name}`}
                        value={pathParams[name] ?? ''}
                        onChange={(event) => onPathChange(name, event.target.value)}
                        placeholder={name === 'id' ? '00000000-0000-4000-8000-000000000000' : name}
                        className={`${inputClass} font-mono`}
                        autoComplete="off"
                    />
                </FieldShell>
            ))}
            {fields.map((field) => (
                <FieldControl
                    key={field.name}
                    field={field}
                    value={values[field.name] ?? ''}
                    onChange={(value) => onChange(field.name, value)}
                    token={token}
                />
            ))}
        </div>
    );
}

function FieldControl({
    field,
    value,
    onChange,
    token,
}: {
    field: DocsField;
    value: string;
    onChange: (value: string) => void;
    token: string | null;
}) {
    const kind = field.type.toLowerCase();
    const hint = field.required ? 'required' : 'optional';

    if (kind === 'boolean') {
        return (
            <FieldShell name={field.name} required={field.required} hint={hint}>
                <div className="flex items-center gap-1 rounded-[9px] border border-line bg-surface-subtle p-1">
                    {(['false', 'true'] as const).map((option) => {
                        const active = value === option;
                        return (
                            <button
                                key={option}
                                type="button"
                                onClick={() => onChange(option)}
                                className={`focus-ring rounded-[7px] px-3 py-1.5 font-mono text-[12.5px] font-medium ${
                                    active ? 'bg-surface text-foreground shadow-xs ring-1 ring-line' : 'text-muted'
                                }`}
                            >
                                {option}
                            </button>
                        );
                    })}
                </div>
            </FieldShell>
        );
    }

    if (kind === 'enum' || field.enumValues.length > 0) {
        return (
            <FieldShell name={field.name} required={field.required} hint={hint}>
                <select
                    id={`try-${field.name}`}
                    value={value}
                    onChange={(event) => onChange(event.target.value)}
                    className={inputClass}
                >
                    <option value="">{field.required ? 'Select…' : 'Default'}</option>
                    {field.enumValues.map((option) => (
                        <option key={option} value={option}>
                            {option}
                        </option>
                    ))}
                </select>
            </FieldShell>
        );
    }

    if (kind === 'relation' || field.relationResource) {
        return (
            <FieldShell name={field.name} required={field.required} hint={hint}>
                <RelationSelect
                    resource={field.relationResource}
                    value={value}
                    onChange={onChange}
                    token={token}
                    required={field.required}
                />
            </FieldShell>
        );
    }

    if (kind === 'json' || kind.startsWith('object') || kind.startsWith('array')) {
        return (
            <FieldShell name={field.name} required={field.required} hint={hint}>
                <textarea
                    id={`try-${field.name}`}
                    rows={4}
                    value={value}
                    onChange={(event) => onChange(event.target.value)}
                    className="focus-ring w-full rounded-[9px] border border-line-strong bg-input-bg px-3 py-2 font-mono text-[13px] text-foreground"
                    placeholder="{}"
                />
            </FieldShell>
        );
    }

    const inputType =
        kind === 'password' || field.name.includes('password')
            ? 'password'
            : kind === 'email' || field.name === 'email'
              ? 'email'
              : kind === 'number' || kind === 'integer'
                ? 'number'
                : 'text';

    return (
        <FieldShell name={field.name} required={field.required} hint={hint}>
            <input
                id={`try-${field.name}`}
                type={inputType}
                value={value}
                onChange={(event) => onChange(event.target.value)}
                className={inputClass}
                autoComplete="off"
            />
        </FieldShell>
    );
}

function FieldShell({
    name,
    required,
    hint,
    children,
}: {
    name: string;
    required: boolean;
    hint: string;
    children: ReactNode;
}) {
    return (
        <label className="block space-y-1.5">
            <span className="flex items-baseline justify-between gap-3">
                <span className="font-mono text-[13px] font-medium text-foreground">{name}</span>
                <span className="text-[11px] text-faint">{required ? 'required' : hint}</span>
            </span>
            {children}
        </label>
    );
}

function RelationSelect({
    resource,
    value,
    onChange,
    token,
    required,
}: {
    resource: string | null;
    value: string;
    onChange: (value: string) => void;
    token: string | null;
    required: boolean;
}) {
    const [options, setOptions] = useState<RelationOption[]>([]);
    const [query, setQuery] = useState('');
    const [error, setError] = useState<string | null>(null);
    const [manual, setManual] = useState(false);

    useEffect(() => {
        if (!resource) return;
        const headers: Record<string, string> = { Accept: 'application/vnd.api+json' };
        if (token) headers.Authorization = `Bearer ${token}`;

        let cancelled = false;
        void fetch(`/v1/${encodeURIComponent(resource)}?_limit=100`, { headers })
            .then(async (response) => {
                if (!response.ok) {
                    throw new Error(`Could not load ${resource}`);
                }
                return (await response.json()) as {
                    data?: { id?: string; attributes?: Record<string, unknown> }[];
                };
            })
            .then((body) => {
                if (cancelled) return;
                const next = (body.data ?? [])
                    .map((row) => ({
                        id: row.id ?? '',
                        label: relationLabel(row.id ?? '', row.attributes ?? {}),
                    }))
                    .filter((row) => row.id !== '');
                setOptions(next);
                setManual(next.length === 0);
                setError(next.length === 0 ? `No ${resource} records were returned. Enter an id.` : null);
            })
            .catch(() => {
                if (!cancelled) {
                    setOptions([]);
                    setManual(true);
                    setError(token ? `Could not load ${resource}. Enter an id.` : 'Log in to load related records.');
                }
            });

        return () => {
            cancelled = true;
        };
    }, [resource, token]);

    const filtered = useMemo(() => {
        const term = query.trim().toLowerCase();
        if (!term) return options;
        return options.filter(
            (option) => option.label.toLowerCase().includes(term) || option.id.toLowerCase().includes(term),
        );
    }, [options, query]);

    if (!resource) {
        return (
            <input
                value={value}
                onChange={(event) => onChange(event.target.value)}
                className={`${inputClass} font-mono`}
                placeholder="UUID"
            />
        );
    }

    if (manual) {
        return (
            <div className="space-y-1.5">
                <input
                    value={value}
                    onChange={(event) => onChange(event.target.value)}
                    className={`${inputClass} font-mono`}
                    placeholder="UUID"
                    required={required}
                />
                {error && <p className="text-[12px] text-muted">{error}</p>}
            </div>
        );
    }

    return (
        <div className="space-y-1.5">
            <input
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                className={inputClass}
                placeholder={`Search ${resource}`}
            />
            <select value={value} onChange={(event) => onChange(event.target.value)} className={inputClass}>
                <option value="">{required ? 'Select a record…' : 'None'}</option>
                {filtered.map((option) => (
                    <option key={option.id} value={option.id}>
                        {option.label}
                    </option>
                ))}
            </select>
            {error && <p className="text-[12px] text-muted">{error}</p>}
        </div>
    );
}

function relationLabel(id: string, attributes: Record<string, unknown>): string {
    const name = ['full_name', 'name', 'title', 'label']
        .map((key) => attributes[key])
        .find((value): value is string => typeof value === 'string' && value.trim() !== '');
    const email = typeof attributes.email === 'string' && attributes.email.trim() !== '' ? attributes.email : null;
    if (name && email && name !== email) {
        return `${name} · ${email}`;
    }
    if (name) return `${name} · ${id.slice(0, 8)}`;
    if (email) return `${email} · ${id.slice(0, 8)}`;
    return id;
}
