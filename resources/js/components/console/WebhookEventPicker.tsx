interface EventOption {
    value: string;
    label: string;
}

export interface EventGroup {
    label: string;
    events: EventOption[];
}

interface Props {
    catalog: EventGroup[];
    value: string[];
    onChange: (events: string[]) => void;
    error?: string;
}

export function WebhookEventPicker({ catalog, value, onChange, error }: Props) {
    const known = new Set(catalog.flatMap((group) => group.events.map((event) => event.value)));
    const extras = value.filter((event) => !known.has(event));

    const toggle = (event: string) => {
        onChange(value.includes(event) ? value.filter((item) => item !== event) : [...value, event]);
    };

    return (
        <div className="space-y-2">
            <span className="text-[13px] font-medium text-soft">Events</span>
            <div className="max-h-64 overflow-y-auto rounded-[10px] border border-line bg-surface-subtle">
                {extras.length > 0 && (
                    <EventGroupRows
                        label="Already selected"
                        events={extras.map((event) => ({ value: event, label: event }))}
                        value={value}
                        onToggle={toggle}
                    />
                )}
                {catalog.map((group) => (
                    <EventGroupRows
                        key={group.label}
                        label={group.label}
                        events={group.events}
                        value={value}
                        onToggle={toggle}
                    />
                ))}
            </div>
            {error && <span className="block text-[12px] text-danger">{error}</span>}
        </div>
    );
}

function EventGroupRows({
    label,
    events,
    value,
    onToggle,
}: {
    label: string;
    events: EventOption[];
    value: string[];
    onToggle: (event: string) => void;
}) {
    return (
        <div className="border-b border-line last:border-b-0">
            <p className="px-3.5 pt-2.5 pb-1 text-[11px] font-semibold tracking-[0.04em] text-faint uppercase">
                {label}
            </p>
            {events.map((event) => (
                <label key={event.value} className="flex items-center justify-between px-3.5 py-2">
                    <span className="font-mono text-[12.5px] text-foreground">{event.label}</span>
                    <input
                        type="checkbox"
                        checked={value.includes(event.value)}
                        onChange={() => onToggle(event.value)}
                        className="size-4 accent-foreground"
                    />
                </label>
            ))}
        </div>
    );
}
