import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import type { SetupProgress } from '../../../types/dashboard';
import { ConsoleButton } from '../ConsoleButton';
import { CheckIcon, PlusIcon } from '../icons';

interface Props {
    setup: SetupProgress;
    onCreateResource: () => void;
}

interface Step {
    label: ReactNode;
    done: boolean;
    action?: ReactNode;
}

const linkClass = 'focus-ring rounded font-medium text-accent-text hover:underline';

export function SetupChecklist({ setup, onCreateResource }: Props) {
    const steps: Step[] = [
        {
            label: 'Create your first resource',
            done: setup.hasResource,
            action: setup.hasResource ? undefined : (
                <ConsoleButton variant="primary" size="sm" onClick={onCreateResource}>
                    <PlusIcon className="size-3.5" />
                    Create first resource
                </ConsoleButton>
            ),
        },
        {
            label: 'Add fields to it',
            done: setup.hasFieldsAttached,
        },
        {
            label: (
                <Link href="/console/permissions" className={linkClass}>
                    Allow a role to use it
                </Link>
            ),
            done: setup.hasPermission,
        },
        {
            label: (
                <Link href="/console/tokens" className={linkClass}>
                    Create an API token
                </Link>
            ),
            done: setup.hasActiveToken,
        },
        {
            label: (
                <>
                    Connect your app or agent using REST <code className="font-mono text-[12.5px]">/v1</code> or MCP{' '}
                    <code className="font-mono text-[12.5px]">/mcp</code>
                </>
            ),
            done: false,
        },
    ];

    return (
        <section className="overflow-hidden rounded-[14px] border border-line bg-surface">
            <div className="border-b border-line px-5 py-3.5">
                <h2 className="text-[14px] font-semibold tracking-[-0.015em] text-foreground">Get started</h2>
            </div>

            <ol className="divide-y divide-line">
                {steps.map((step, index) => (
                    <li
                        key={index}
                        className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 px-5 py-3 text-[13.5px]"
                    >
                        <span className="flex min-w-0 items-center gap-3">
                            <span
                                aria-hidden
                                className={`flex size-6 shrink-0 items-center justify-center rounded-full border font-mono text-[11.5px] ${
                                    step.done
                                        ? 'border-success/30 bg-success/10 text-success'
                                        : 'border-line-strong bg-surface-subtle text-muted'
                                }`}
                            >
                                {step.done ? <CheckIcon className="size-3.5" /> : index + 1}
                            </span>
                            <span className={step.done ? 'text-muted' : 'text-foreground'}>
                                {step.label}
                                {step.done && <span className="sr-only"> (done)</span>}
                            </span>
                        </span>
                        {step.action}
                    </li>
                ))}
            </ol>

            <div className="border-t border-line bg-surface-subtle/50 px-5 py-3 text-[12.5px] text-muted">
                <Link href="/console/config" className={linkClass}>
                    Already have a schema? Import charter.toml
                </Link>
            </div>
        </section>
    );
}
