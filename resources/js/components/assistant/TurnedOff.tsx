import { Link } from '@inertiajs/react';

interface Props {
    reason: string | null;
    settingsUrl: string;
}

function Reason({ reason }: { reason: string | null }) {
    return (reason || 'Assistant is turned off.').split(/`?(CHARTER_[A-Z_]+)`?/).map((part, index) =>
        index % 2 === 1 ? (
            <code key={index} className="font-mono text-[12px]">
                {part}
            </code>
        ) : (
            part
        ),
    );
}

function OpenSettings({ settingsUrl, className = '' }: { settingsUrl: string; className?: string }) {
    return (
        <Link
            href={settingsUrl}
            className={`focus-ring inline-flex h-8 shrink-0 items-center rounded-[8px] border border-line bg-surface px-3 text-[13px] font-medium whitespace-nowrap text-foreground transition-colors hover:border-line-strong hover:bg-surface-subtle dark:border-line-strong ${className}`}
        >
            Open Assistant settings
        </Link>
    );
}

/** Fills the chat panel when no conversation is open. */
export function TurnedOffPanel({ reason, settingsUrl }: Props) {
    return (
        <div className="flex flex-1 flex-col items-center justify-center px-6 py-5 text-center">
            <h2 className="text-[15px] leading-[22px] font-medium text-foreground">Assistant is turned off</h2>
            <p className="mt-1.5 max-w-sm text-[13px] leading-[21px] text-muted">
                <Reason reason={reason?.replace(/^Assistant is\b/, 'It is') ?? null} /> You can still read and delete
                saved conversations.
            </p>
            <OpenSettings settingsUrl={settingsUrl} className="mt-5" />
        </div>
    );
}

/** Takes the composer's place under a past conversation. */
export function TurnedOffNotice({ reason, settingsUrl }: Props) {
    return (
        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-line bg-surface-subtle/60 px-4 py-3">
            <p className="text-[13px] leading-5 text-muted">
                <Reason reason={reason} />
            </p>
            <OpenSettings settingsUrl={settingsUrl} />
        </div>
    );
}
