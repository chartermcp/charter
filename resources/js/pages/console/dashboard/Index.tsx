import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { CreateResourceDrawer } from '../../../components/console/CreateResourceDrawer';
import {
    AttentionList,
    AuditLedgerPulseCard,
    AuditSourceDonut,
    ConnectionDetails,
    KpiStrip,
    RecentChanges,
    RecordActivityChart,
    ResourceDistributionCard,
    SetupChecklist,
} from '../../../components/console/dashboard';
import { KeyIcon, PlusIcon } from '../../../components/console/icons';
import { PageHeader } from '../../../components/console/PageHeader';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { DashboardPageProps } from '../../../types/dashboard';

export default function DashboardIndex({
    window: activeWindow,
    attention,
    recentChanges,
    setup,
    connection,
    kpis,
    recordActivity,
    auditSources,
    resourceDistribution,
    ledgerPulse,
}: DashboardPageProps) {
    const [newResourceOpen, setNewResourceOpen] = useState(false);
    const hasResources = setup.hasResource;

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
                <KpiStrip kpis={kpis} />

                <AttentionList items={attention} />

                <ConnectionDetails connection={connection} />

                {hasResources ? (
                    <>
                        <RecordActivityChart window={activeWindow} data={recordActivity} />
                        <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                            <AuditSourceDonut
                                total={auditSources.total}
                                slices={auditSources.slices}
                                window={activeWindow}
                            />
                            <ResourceDistributionCard data={resourceDistribution} window={activeWindow} />
                        </div>
                        <AuditLedgerPulseCard data={ledgerPulse} />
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
