import { usePage } from '@inertiajs/react';
import { useEffect } from 'react';

import type { SharedPageProps } from '../../types/console';
import { ConsoleButton } from './ConsoleButton';
import { AlertTriangleIcon } from './icons';

interface Props {
    open: boolean;
    onClose: () => void;
    onConfirm: () => void;
    title: string;
    targetLabel: string;
    description: string;
    confirmLabel: string;
    processing?: boolean;
}

export function ConfirmDialog({
    open,
    onClose,
    onConfirm,
    title,
    targetLabel,
    description,
    confirmLabel,
    processing = false,
}: Props) {
    const { props } = usePage<SharedPageProps>();
    const environment = props.console?.environment ?? 'prod';

    useEffect(() => {
        if (!open) {
            return;
        }

        const handleKeyDown = (event: KeyboardEvent) => {
            if (event.key === 'Escape' && !processing) {
                onClose();
            }
        };

        window.addEventListener('keydown', handleKeyDown);
        return () => window.removeEventListener('keydown', handleKeyDown);
    }, [open, onClose, processing]);

    if (!open) {
        return null;
    }

    return (
        <div
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="confirm-dialog-title"
            className="fixed inset-0 z-50 flex items-center justify-center p-4"
        >
            <div
                aria-hidden
                onClick={processing ? undefined : onClose}
                className="absolute inset-0 bg-[#18121f]/35 backdrop-blur-[2px] dark:bg-black/65"
            />

            <div className="relative z-10 w-full max-w-[440px] overflow-hidden rounded-[14px] border border-line bg-surface shadow-[0_24px_64px_rgba(0,0,0,0.28)]">
                <div className="space-y-3 p-5">
                    <div className="flex items-start gap-3">
                        <span className="mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-[9px] border border-danger/30 bg-danger/10 text-danger">
                            <AlertTriangleIcon className="size-4" />
                        </span>
                        <div className="min-w-0 space-y-1">
                            <h3
                                id="confirm-dialog-title"
                                className="text-[15.5px] font-semibold tracking-[-0.015em] text-foreground"
                            >
                                {title}
                            </h3>
                            <p className="text-[13px] leading-relaxed text-muted">{description}</p>
                        </div>
                    </div>

                    <div className="flex items-center justify-between rounded-[9px] border border-line bg-surface-subtle px-3.5 py-2.5 text-[12.5px]">
                        <span className="truncate font-mono font-medium text-foreground">{targetLabel}</span>
                        <span className="ml-2 shrink-0 rounded-full border border-line bg-surface px-2 py-0.5 font-mono text-[10.5px] text-muted">
                            env: {environment}
                        </span>
                    </div>
                </div>

                <div className="flex items-center justify-end gap-2 border-t border-line bg-surface-subtle/60 px-5 py-3">
                    <ConsoleButton variant="secondary" size="sm" disabled={processing} onClick={onClose}>
                        Cancel
                    </ConsoleButton>
                    <ConsoleButton variant="danger" size="sm" processing={processing} onClick={onConfirm}>
                        {confirmLabel}
                    </ConsoleButton>
                </div>
            </div>
        </div>
    );
}
