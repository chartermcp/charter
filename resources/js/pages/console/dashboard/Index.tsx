import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { CreateResourceDrawer } from '../../../components/console/CreateResourceDrawer';
import {
    AttentionList,
    ConnectionDetails,
    KpiStrip,
    RecentChanges,
    RecordActivityChart,
    ResourceList,
    SetupChecklist,
} from '../../../components/console/dashboard';
import { KeyIcon, PlusIcon } from '../../../components/console/icons';
import { PageHeader } from '../../../components/console/PageHeader';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { DashboardPageProps } from '../../../types/dashboard';

export default function DashboardIndex({
    window: activeWindow,
    resources,
    totals,
    attention,
    recentChanges,
    setup,
    connection,
    kpis,
    recordActivity,
}: DashboardPageProps) {
    const [newResourceOpen, setNewResourceOpen] = useState(false);
    const hasResources = resources.length > 0;

    return (
        <ConsoleLayout title="Overview" breadcrumbs={[{ label: 'Charter' }, { label: 'Overview' }]}>
            <PageHeader
                title="Overview"
                subtitle="Your resources, how to connect, and anything that needs attention."
                actions={
                    <>
                        <Link
                            href="/console/tokens"
                            className="focus-ring inline-flex h-8 shrink-0 items-center justify-center gap-1.5 rounded-[8px] border border-line bg-surface px-3 text-[13px] font-medium text-foreground transition-colors hover:border-line-strong hover:bg-surface-subtle"
                        >
                            <KeyIcon className="size-3.5" />
                            Create API token
                        </Link>
                        <ConsoleButton variant="primary" size="sm" onClick={() => setNewResourceOpen(true)}>
                            <PlusIcon className="size-3.5" />
                            New resource
                        </ConsoleButton>
                    </>
                }
            />

            <div className="mt-6 space-y-4">
                <AttentionList items={attention} />

                <ConnectionDetails connection={connection} />

                {hasResources ? (
                    <>
                        <KpiStrip kpis={kpis} />
                        <ResourceList resources={resources} totals={totals} />
                        <RecordActivityChart window={activeWindow} data={recordActivity} />
                        <RecentChanges changes={recentChanges} />
                    </>
                ) : (
                    <SetupChecklist setup={setup} onCreateResource={() => setNewResourceOpen(true)} />
                )}
            </div>

            <CreateResourceDrawer open={newResourceOpen} onClose={() => setNewResourceOpen(false)} />
        </ConsoleLayout>
    );
}
