import { type KeyboardEvent, useEffect, useId, useRef, useState } from 'react';

import { CheckIcon, ChevronDownIcon } from '../console/icons';

export interface KeyOption {
    value: string;
    name: string;
    /** The provider, when the name alone does not say it. */
    provider?: string;
    isDefault?: boolean;
}

export interface KeyGroup {
    /** Left out for the automatic choice, which stands above the groups. */
    label?: string;
    options: KeyOption[];
}

interface Props {
    label: string;
    groups: KeyGroup[];
    value: string;
    disabled?: boolean;
    onChange: (value: string) => void;
}

function providerText(option: KeyOption): string {
    return [option.provider, option.isDefault ? '(default)' : ''].filter(Boolean).join(' ');
}

/** A select-only combobox. The menu is placed against the nearest positioned ancestor, the chat header. */
export function KeyPicker({ label, groups, value, disabled = false, onChange }: Props) {
    const id = useId();
    const [open, setOpen] = useState(false);
    const [active, setActive] = useState(0);
    const rootRef = useRef<HTMLDivElement>(null);
    const menuRef = useRef<HTMLDivElement>(null);
    const typedRef = useRef({ text: '', at: 0 });

    const options = groups.flatMap((group) => group.options);
    const selectedIndex = Math.max(
        0,
        options.findIndex((option) => option.value === value),
    );
    const selected = options[selectedIndex];
    const expanded = open && !disabled;
    const optionId = (index: number) => `${id}-option-${index}`;

    useEffect(() => {
        if (!expanded) {
            return;
        }
        const close = (event: PointerEvent) => {
            if (!rootRef.current?.contains(event.target as Node)) {
                setOpen(false);
            }
        };
        document.addEventListener('pointerdown', close);
        return () => document.removeEventListener('pointerdown', close);
    }, [expanded]);

    useEffect(() => {
        if (expanded) {
            menuRef.current?.querySelector('[data-active]')?.scrollIntoView({ block: 'nearest' });
        }
    }, [expanded, active]);

    const show = (index = selectedIndex) => {
        setActive(index);
        setOpen(true);
    };

    const choose = (index: number) => {
        const option = options[index];
        if (option) {
            onChange(option.value);
        }
        setOpen(false);
    };

    /** Jump to the next name that starts with what was typed, as a native select does. */
    const jumpTo = (character: string) => {
        const now = Date.now();
        const typed = typedRef.current;
        const text = (now - typed.at < 600 ? typed.text : '') + character.toLowerCase();
        typedRef.current = { text, at: now };

        const from = expanded ? active : selectedIndex;
        const start = text.length === 1 ? from + 1 : from;
        const match = options
            .map((_, offset) => (start + offset) % options.length)
            .find((index) => options[index].name.toLowerCase().startsWith(text));
        if (match !== undefined) {
            show(match);
        }
    };

    const onKeyDown = (event: KeyboardEvent) => {
        if (event.ctrlKey || event.metaKey) {
            return;
        }
        const last = options.length - 1;

        if (event.key === 'Tab') {
            setOpen(false);
            return;
        }
        if (event.key === 'Escape') {
            if (expanded) {
                event.preventDefault();
                setOpen(false);
            }
            return;
        }

        if (event.key === 'Enter' || event.key === ' ') {
            if (expanded) {
                choose(active);
            } else {
                show();
            }
        } else if (event.key === 'ArrowDown') {
            show(expanded ? Math.min(active + 1, last) : selectedIndex);
        } else if (event.key === 'ArrowUp') {
            show(expanded ? Math.max(active - 1, 0) : selectedIndex);
        } else if (event.key === 'Home') {
            show(0);
        } else if (event.key === 'End') {
            show(last);
        } else if (event.key.length === 1) {
            jumpTo(event.key);
        } else {
            return;
        }
        event.preventDefault();
    };

    let index = -1;

    return (
        <div ref={rootRef} className="flex min-w-0 items-center gap-2">
            <span id={`${id}-label`} className="text-[12.5px] text-muted">
                {label}
            </span>
            <button
                type="button"
                role="combobox"
                aria-haspopup="listbox"
                aria-expanded={expanded}
                aria-controls={`${id}-menu`}
                aria-activedescendant={expanded ? optionId(active) : undefined}
                aria-labelledby={`${id}-label ${id}-value`}
                disabled={disabled}
                onClick={() => (expanded ? setOpen(false) : show())}
                onKeyDown={onKeyDown}
                className="focus-ring flex h-9 max-w-[248px] min-w-0 items-center justify-between gap-3 rounded-[9px] border border-line-strong bg-input-bg px-2.5 text-[13px] text-foreground disabled:cursor-not-allowed disabled:opacity-50 @xl:w-[248px]"
            >
                <span id={`${id}-value`} className="truncate">
                    {[selected?.name, selected && providerText(selected)].filter(Boolean).join(' · ')}
                </span>
                <ChevronDownIcon aria-hidden className="size-3 shrink-0 text-faint" />
            </button>

            {expanded && (
                <div
                    ref={menuRef}
                    id={`${id}-menu`}
                    role="listbox"
                    aria-labelledby={`${id}-label`}
                    className="absolute top-[calc(100%-6px)] right-4 z-20 max-h-[min(360px,50svh)] w-[min(340px,calc(100cqw-32px))] divide-y divide-line overflow-y-auto rounded-[10px] border border-line-strong bg-surface shadow-[0_12px_32px_rgba(0,0,0,0.16)]"
                >
                    {groups.map((group, groupIndex) => (
                        <div
                            key={group.label ?? 'automatic'}
                            role="group"
                            aria-labelledby={group.label ? `${id}-group-${groupIndex}` : undefined}
                            className="p-1"
                        >
                            {group.label && (
                                <p
                                    id={`${id}-group-${groupIndex}`}
                                    className="px-2 pt-1 pb-1 text-[11.5px] leading-4 font-medium text-faint"
                                >
                                    {group.label}
                                </p>
                            )}
                            {group.options.map((option) => {
                                index += 1;
                                const position = index;
                                const isSelected = position === selectedIndex;
                                return (
                                    <div
                                        key={option.value}
                                        id={optionId(position)}
                                        role="option"
                                        aria-selected={isSelected}
                                        data-active={position === active || undefined}
                                        title={option.name}
                                        // Keeps focus on the button, which handles the keyboard.
                                        onPointerDown={(event) => event.preventDefault()}
                                        onPointerMove={() => setActive(position)}
                                        onClick={() => choose(position)}
                                        className={`flex h-8 cursor-default items-center gap-2 rounded-[6px] px-2 ${
                                            position === active ? 'bg-foreground/[0.06]' : ''
                                        }`}
                                    >
                                        <span className="flex size-3.5 shrink-0 items-center justify-center">
                                            {isSelected && (
                                                <CheckIcon aria-hidden className="size-3.5 text-foreground" />
                                            )}
                                        </span>
                                        <span
                                            className={`truncate text-[13px] text-foreground ${isSelected ? 'font-medium' : ''}`}
                                        >
                                            {option.name}
                                        </span>
                                        {providerText(option) && (
                                            <span className="shrink-0 text-[12px] text-muted">
                                                {providerText(option)}
                                            </span>
                                        )}
                                    </div>
                                );
                            })}
                        </div>
                    ))}
                </div>
            )}
        </div>
    );
}
