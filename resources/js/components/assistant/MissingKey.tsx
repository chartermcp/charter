import { Link } from '@inertiajs/react';

import { PlusIcon } from '../console/icons';

interface Props {
    /** Stored keys are ignored, so adding one would not help. */
    envOverride: boolean;
    settingsUrl: string;
}

function AddPersonalKey({ settingsUrl, className = '' }: { settingsUrl: string; className?: string }) {
    return (
        <Link
            href={`${settingsUrl}?add=personal`}
            className={`focus-ring inline-flex h-8 shrink-0 items-center gap-1.5 rounded-[8px] bg-foreground px-3 text-[13px] font-medium whitespace-nowrap text-ink transition-colors hover:bg-[var(--btn-primary-hover)] ${className}`}
        >
            <PlusIcon aria-hidden className="size-3.5" />
            Add personal key
        </Link>
    );
}

/** Fills the chat panel when no conversation is open. */
export function MissingKeyPanel({ envOverride, settingsUrl }: Props) {
    return (
        <div className="flex flex-1 flex-col items-center justify-center px-6 py-5 text-center">
            <h2 className="text-[15px] leading-[22px] font-medium text-foreground">
                {envOverride ? 'Assistant needs a provider key' : 'Add a provider key to start chatting'}
            </h2>
            <p className="mt-1.5 max-w-[352px] text-[13px] leading-[21px] text-muted">
                {envOverride
                    ? 'This deployment uses its own credentials. Set a provider key in its environment to start chatting.'
                    : 'Assistant sends your questions to an AI provider. Only you can use the personal keys you add.'}
            </p>
            {!envOverride && (
                <>
                    <AddPersonalKey settingsUrl={settingsUrl} className="mt-5" />
                    <p className="mt-5 max-w-[440px] text-[12.5px] leading-[18px] text-muted">
                        To share a key with everyone who has console access, add a system key in Settings.
                    </p>
                </>
            )}
        </div>
    );
}

/** Takes the composer's place under a past conversation. */
export function MissingKeyNotice({ envOverride, settingsUrl }: Props) {
    return (
        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-line bg-surface-subtle/60 px-4 py-3">
            <p className="text-[13px] leading-5 text-muted">
                {envOverride ? (
                    'This deployment uses its own credentials. Set a provider key in its environment to continue this conversation.'
                ) : (
                    <>
                        Add a provider key to continue this conversation. To share a key with everyone who has console
                        access, add a system key in{' '}
                        <Link
                            href={settingsUrl}
                            className="focus-ring rounded-[2px] font-medium text-foreground underline underline-offset-2"
                        >
                            Settings
                        </Link>
                        .
                    </>
                )}
            </p>
            {!envOverride && <AddPersonalKey settingsUrl={settingsUrl} />}
        </div>
    );
}
