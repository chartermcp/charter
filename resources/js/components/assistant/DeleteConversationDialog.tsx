import { useLayoutEffect, useRef } from 'react';

import { ConsoleButton } from '../console/ConsoleButton';

interface Props {
    title: string;
    deleting: boolean;
    onCancel: () => void;
    onConfirm: () => void;
}

/** Uses the native modal dialog for its focus trap, Escape handling and focus return. */
export function DeleteConversationDialog({ title, deleting, onCancel, onConfirm }: Props) {
    const ref = useRef<HTMLDialogElement>(null);

    // A layout effect closes the dialog before it leaves the page, which is what returns focus.
    useLayoutEffect(() => {
        const dialog = ref.current;
        dialog?.showModal();
        return () => dialog?.close();
    }, []);

    return (
        <dialog
            ref={ref}
            role="alertdialog"
            aria-labelledby="delete-conversation-title"
            aria-describedby="delete-conversation-description"
            onCancel={(event) => {
                event.preventDefault();
                if (!deleting) {
                    onCancel();
                }
            }}
            className="m-auto w-[calc(100%-2rem)] max-w-[400px] rounded-[14px] border border-line bg-surface p-5 text-foreground shadow-[0_24px_64px_rgba(0,0,0,0.28)] backdrop:bg-[#18121f]/35 backdrop:backdrop-blur-[2px] dark:backdrop:bg-black/65"
        >
            <h2 id="delete-conversation-title" className="text-[15.5px] font-semibold">
                Delete conversation?
            </h2>
            <p
                id="delete-conversation-description"
                className="mt-1.5 text-[13px] leading-relaxed text-muted [overflow-wrap:anywhere]"
            >
                This deletes "{title}" and its messages.
            </p>
            <div className="mt-5 flex justify-end gap-2">
                <ConsoleButton size="sm" autoFocus disabled={deleting} onClick={onCancel}>
                    Cancel
                </ConsoleButton>
                <ConsoleButton variant="danger" size="sm" processing={deleting} onClick={onConfirm}>
                    Delete
                </ConsoleButton>
            </div>
        </dialog>
    );
}
