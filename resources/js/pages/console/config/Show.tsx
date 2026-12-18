import { useForm, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { PageHeader } from '../../../components/console/PageHeader';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { StatusPill } from '../../../components/console/StatusPill';
import { CheckIcon, CopyIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { SharedPageProps } from '../../../types/console';

interface PlanChange {
    op: 'create' | 'update' | 'delete';
    kind: string;
    label: string;
}

interface ValidationPlan {
    changes: PlanChange[];
    unchanged: number;
    prune: boolean;
}

interface Props {
    toml: string;
}

export default function ConfigShow({ toml }: Props) {
    const page = usePage<SharedPageProps>();
    const flash = page.flash as { configPlan?: ValidationPlan } | undefined;
    const plan = flash?.configPlan ?? null;

    const [mode, setMode] = useState<'export' | 'import'>('export');
    const [copied, setCopied] = useState(false);
    const [confirmImportOpen, setConfirmImportOpen] = useState(false);

    const form = useForm({
        toml,
        prune: false,
    });

    const copyToml = () => {
        void navigator.clipboard?.writeText(toml);
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1600);
    };

    const runValidate = (event: React.FormEvent) => {
        event.preventDefault();
        form.post('/console/config/validate', {
            preserveScroll: true,
        });
    };

    const confirmApplyImport = () => {
        form.post('/console/config/import', {
            preserveScroll: true,
            onFinish: () => setConfirmImportOpen(false),
        });
    };

    return (
        <ConsoleLayout
            title="charter.toml"
            breadcrumbs={[{ label: 'System' }, { label: 'charter.toml', mono: true }]}
            topBarActions={
                <>
                    <ConsoleButton variant="secondary" size="sm" onClick={copyToml}>
                        {copied ? <CheckIcon className="size-3.5 text-success" /> : <CopyIcon className="size-3.5" />}
                        {copied ? 'Copied' : 'Copy TOML'}
                    </ConsoleButton>
                    <a
                        href="/console/config/export"
                        className="focus-ring inline-flex h-8 items-center rounded-[8px] bg-foreground px-3 text-[13px] font-medium text-ink hover:bg-[var(--btn-primary-hover)]"
                    >
                        Download charter.toml
                    </a>
                </>
            }
        >
            <PageHeader
                title="charter.toml"
                monoTitle
                subtitle="Declarative snapshot of your resources, fields, bindings, roles, and permissions. Validate changes before applying."
            />

            <div className="mt-5">
                <SegmentedControl>
                    <SegmentedTab label="Live Export" active={mode === 'export'} onClick={() => setMode('export')} />
                    <SegmentedTab
                        label="Validate & Import"
                        active={mode === 'import'}
                        onClick={() => setMode('import')}
                    />
                </SegmentedControl>
            </div>

            {mode === 'export' ? (
                <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                    <div className="flex items-center justify-between border-b border-line bg-surface-subtle px-4 py-2.5 text-[12px] text-muted">
                        <span className="font-mono">charter.toml (live database snapshot)</span>
                        <span className="font-mono">{toml.split('\n').length} lines</span>
                    </div>
                    <pre className="max-h-[620px] overflow-auto bg-code-bg p-5 font-mono text-[12.5px] leading-relaxed text-soft">
                        {toml}
                    </pre>
                </div>
            ) : (
                <div className="mt-5 space-y-5">
                    <form onSubmit={runValidate} className="space-y-4 rounded-[14px] border border-line bg-surface p-5">
                        <div className="flex flex-wrap items-center justify-between gap-3">
                            <p className="text-[13px] text-muted">
                                Edit or paste a <span className="font-mono text-foreground">charter.toml</span> document
                                to preview the exact diff before syncing.
                            </p>
                            <label className="inline-flex items-center gap-2 text-[13px] text-foreground">
                                <input
                                    type="checkbox"
                                    checked={form.data.prune}
                                    onChange={(event) => form.setData('prune', event.target.checked)}
                                    className="size-4 accent-foreground"
                                />
                                Prune items missing from TOML
                            </label>
                        </div>

                        <textarea
                            rows={16}
                            value={form.data.toml}
                            onChange={(event) => form.setData('toml', event.target.value)}
                            className="focus-ring w-full rounded-[10px] border border-line-strong bg-code-bg p-4 font-mono text-[12.5px] leading-relaxed text-foreground"
                        />
                        {form.errors.toml && (
                            <p role="alert" className="text-[13px] text-danger">
                                {form.errors.toml}
                            </p>
                        )}

                        <div className="flex flex-wrap items-center justify-end gap-2">
                            <ConsoleButton variant="secondary" type="submit" processing={form.processing}>
                                Validate (dry run)
                            </ConsoleButton>
                            <ConsoleButton
                                variant="primary"
                                disabled={form.processing}
                                onClick={() => setConfirmImportOpen(true)}
                            >
                                Apply charter.toml
                            </ConsoleButton>
                        </div>
                    </form>

                    {plan && (
                        <div className="overflow-hidden rounded-[14px] border border-line bg-surface">
                            <div className="flex items-center justify-between border-b border-line bg-surface-subtle px-4 py-3 text-[13px]">
                                <span className="font-medium text-foreground">Dry-run plan</span>
                                <span className="font-mono text-[12px] text-muted">
                                    {plan.changes.length} change(s) · {plan.unchanged} unchanged
                                </span>
                            </div>
                            {plan.changes.length === 0 ? (
                                <p className="px-4 py-6 text-center text-[13px] text-muted">
                                    No differences between this TOML and the live registry.
                                </p>
                            ) : (
                                <ul className="divide-y divide-line">
                                    {plan.changes.map((change, idx) => (
                                        <li
                                            key={`${change.kind}-${change.label}-${idx}`}
                                            className="flex items-center justify-between px-4 py-2.5 text-[13px]"
                                        >
                                            <div className="flex items-center gap-2.5">
                                                <StatusPill
                                                    label={change.op}
                                                    tone={
                                                        change.op === 'create'
                                                            ? 'enabled'
                                                            : change.op === 'delete'
                                                              ? 'disabled'
                                                              : 'warning'
                                                    }
                                                />
                                                <span className="font-mono text-[12px] text-faint">{change.kind}</span>
                                                <span className="font-mono text-[13px] text-foreground">
                                                    {change.label}
                                                </span>
                                            </div>
                                        </li>
                                    ))}
                                </ul>
                            )}
                        </div>
                    )}
                </div>
            )}

            <ConfirmDialog
                open={confirmImportOpen}
                onClose={() => setConfirmImportOpen(false)}
                onConfirm={confirmApplyImport}
                title="Apply charter.toml changes?"
                targetLabel={form.data.prune ? 'charter.toml (with prune enabled)' : 'charter.toml'}
                description={
                    form.data.prune
                        ? 'Applying with prune enabled will create, update, and soft-delete resources, fields, roles, and permissions missing from the TOML.'
                        : 'Applying will sync all resources, fields, bindings, roles, and permissions defined in this TOML.'
                }
                confirmLabel="Apply changes"
                processing={form.processing}
            />
        </ConsoleLayout>
    );
}
