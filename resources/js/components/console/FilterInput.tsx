import { useEffect, useRef } from 'react';

import { SearchIcon, XIcon } from './icons';

interface Props {
    value: string;
    onChange: (value: string) => void;
    placeholder?: string;
    shortcut?: string;
    className?: string;
}

export function FilterInput({ value, onChange, placeholder = 'Filter...', shortcut = '/', className = '' }: Props) {
    const inputRef = useRef<HTMLInputElement>(null);

    useEffect(() => {
        if (shortcut !== '/') {
            return;
        }

        const handleKeyDown = (event: KeyboardEvent) => {
            const target = event.target as HTMLElement | null;
            const inInput =
                target?.tagName === 'INPUT' ||
                target?.tagName === 'TEXTAREA' ||
                target?.tagName === 'SELECT' ||
                target?.isContentEditable;
            if (!inInput && event.key === '/' && !event.metaKey && !event.ctrlKey && !event.altKey) {
                event.preventDefault();
                inputRef.current?.focus();
            }
        };

        window.addEventListener('keydown', handleKeyDown);
        return () => window.removeEventListener('keydown', handleKeyDown);
    }, [shortcut]);

    return (
        <div className={`relative flex items-center ${className}`}>
            <SearchIcon className="pointer-events-none absolute left-3 size-3.5 text-faint" />
            <input
                ref={inputRef}
                type="search"
                value={value}
                onChange={(event) => onChange(event.target.value)}
                placeholder={placeholder}
                className="focus-ring h-9 w-full rounded-[9px] border border-line bg-input-bg pr-9 pl-8.5 text-[13.5px] text-foreground placeholder:text-faint transition-colors focus:border-line-strong"
            />
            {value ? (
                <button
                    type="button"
                    aria-label="Clear filter"
                    onClick={() => onChange('')}
                    className="absolute right-2 rounded p-0.5 text-faint hover:text-foreground"
                >
                    <XIcon className="size-3.5" />
                </button>
            ) : (
                shortcut && (
                    <kbd className="pointer-events-none absolute right-2.5 hidden rounded border border-line bg-surface-subtle px-1.5 py-0.5 font-mono text-[10px] text-faint sm:inline-block">
                        {shortcut}
                    </kbd>
                )
            )}
        </div>
    );
}
