import { router } from '@inertiajs/react';
import { useState } from 'react';

import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { CreateResourceDrawer } from '../../../components/console/CreateResourceDrawer';
import {
    AuditLedgerPulseCard,
    AuditSourceDonut,
    DashboardKpiCard,
    MiniAreaSparkline,
    MiniBarSparkline,
    RecordActivityChart,
    ResourceDistributionCard,
    SchemaBlocks,
    SystemPostureCard,
    TokenHealthPips,
} from '../../../components/console/dashboard';
import { DownloadIcon, PlusIcon } from '../../../components/console/icons';
import { PageHeader } from '../../../components/console/PageHeader';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { DashboardPageProps, DashboardWindow } from '../../../types/dashboard';

const WINDOWS: { value: DashboardWindow; label: string }[] = [
    { value: '24h', label: '24h' },
    { value: '7d', label: '7d' },
    { value: '30d', label: '30d' },
    { value: '90d', label: '90d' },
];

export default function DashboardIndex({
    window: activeWindow,
    windowLabel,
    kpis,
    recordActivity,
    auditSources,
    resourceDistribution,
    ledgerPulse,
    posture,
}: DashboardPageProps) {
    const [newResourceOpen, setNewResourceOpen] = useState(false);

    const switchWindow = (nextWindow: DashboardWindow) => {
        if (nextWindow === activeWindow) return;
        router.get(
            '/console',
            { window: nextWindow },
            {
                preserveState: true,
                preserveScroll: true,
                replace: true,
            },
        );
    };

    const { liveRecords, schemaSurface, controlPlaneEvents, accessAndTokens } = kpis;

    // Posture card 1: Schema & Public Surface
    const allProvisioned = schemaSurface.resources > 0 && schemaSurface.unprovisionedCount === 0;
    const schemaStatus =
        schemaSurface.resources === 0
            ? { label: 'Empty', tone: 'neutral' as const }
            : allProvisioned
              ? { label: 'Provisioned', tone: 'enabled' as const }
              : {
                    label: `${schemaSurface.unprovisionedCount} pending`,
                    tone: 'warning' as const,
                };
    const publicEndpoints: string[] = [];
    if (posture.openapiEnabled) publicEndpoints.push('OpenAPI /openapi.json');
    if (posture.docsEnabled) publicEndpoints.push('Docs /docs');
    const schemaMeta =
        publicEndpoints.length > 0 ? `${publicEndpoints.join(' · ')} enabled` : 'Public docs & OpenAPI disabled';

    // Posture card 2: Access & Token Hygiene
    const tokenStatus =
        accessAndTokens.expiringSoonTokens > 0
            ? {
                  label: `${accessAndTokens.expiringSoonTokens} expiring`,
                  tone: 'warning' as const,
              }
            : { label: 'Healthy', tone: 'enabled' as const };
    const tokenSummary = accessAndTokens.nextExpiringToken
        ? `${accessAndTokens.activeTokens} active · ${accessAndTokens.revokedTokens} revoked · ${accessAndTokens.expiredTokens} expired. Next: "${accessAndTokens.nextExpiringToken.name}" in ${accessAndTokens.nextExpiringToken.daysRemaining}d.`
        : `${accessAndTokens.activeTokens} active · ${accessAndTokens.revokedTokens} revoked · ${accessAndTokens.expiredTokens} expired · ${accessAndTokens.verifiedUsers}/${accessAndTokens.totalUsers} users verified.`;
    const ssoMeta =
        posture.ssoProviders.length > 0
            ? `SSO: ${posture.ssoProviders.join(', ')} (${accessAndTokens.ssoUsers} linked)`
            : `${posture.authMode} auth · signup ${posture.signupEnabled ? 'open' : 'closed'}`;

    // Posture card 3: Runtime & Telemetry
    const runtimeStatus = posture.otelEnabled
        ? { label: 'OTLP active', tone: 'enabled' as const }
        : { label: 'Local traces', tone: 'neutral' as const };
    const runtimeSummary = posture.otelEnabled
        ? `OpenTelemetry OTLP exporter configured under service "charter" in ${posture.appEnv} mode.`
        : `Running Charter v${posture.version} in ${posture.appEnv} mode. Set OTEL_EXPORTER_OTLP_ENDPOINT to stream traces.`;
    const runtimeMeta = `auth=${posture.authMode} · signup=${posture.signupEnabled ? 'on' : 'off'}`;

    return (
        <ConsoleLayout
            title="System Overview"
            breadcrumbs={[{ label: 'Charter' }, { label: 'System Overview' }]}
            topBarBadge={
                <span className="inline-flex items-center gap-1.5 rounded-full border border-line bg-surface px-2.5 py-0.5 font-mono text-[11px] text-muted">
                    <span className="size-1.5 rounded-full bg-success" />
                    {posture.appEnv} · v{posture.version}
                </span>
            }
            topBarActions={
                <>
                    <a
                        href="/console/config/export"
                        className="focus-ring inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-line-strong bg-surface px-2.5 text-[12.5px] font-medium text-foreground transition-colors hover:bg-surface-subtle"
                    >
                        <DownloadIcon className="size-3.5" />
                        Export TOML
                    </a>
                    <ConsoleButton variant="primary" size="sm" onClick={() => setNewResourceOpen(true)}>
                        <PlusIcon className="size-3.5" />
                        New Resource
                    </ConsoleButton>
                </>
            }
        >
            <PageHeader
                title="System Overview"
                subtitle="Live records, schema surface, control-plane audit activity, and token posture."
                actions={
                    <SegmentedControl>
                        {WINDOWS.map((option) => (
                            <SegmentedTab
                                key={option.value}
                                label={option.label}
                                active={activeWindow === option.value}
                                onClick={() => switchWindow(option.value)}
                            />
                        ))}
                    </SegmentedControl>
                }
            />

            {/* Row 1: KPI Strip */}
            <div className="mt-6 grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-4">
                <DashboardKpiCard
                    label="Live Records"
                    value={liveRecords.total.toLocaleString()}
                    badge={{
                        label: `+${liveRecords.addedInWindow.toLocaleString()} (${windowLabel})`,
                        tone: liveRecords.addedInWindow > 0 ? 'accent' : 'neutral',
                    }}
                    meta={`Across ${liveRecords.resourceCount} ${liveRecords.resourceCount === 1 ? 'resource' : 'resources'}`}
                    visual={
                        <MiniBarSparkline values={liveRecords.dailyCreated} ariaLabel="Records created sparkline" />
                    }
                />

                <DashboardKpiCard
                    label="Schema Surface"
                    value={schemaSurface.resources.toLocaleString()}
                    badge={{
                        label:
                            schemaSurface.unprovisionedCount > 0
                                ? `${schemaSurface.unprovisionedCount} pending`
                                : `${schemaSurface.fields} fields`,
                        tone: schemaSurface.unprovisionedCount > 0 ? 'warning' : 'neutral',
                    }}
                    meta={`${schemaSurface.bindings.toLocaleString()} bindings · ${schemaSurface.permissions.toLocaleString()} RBAC grants`}
                    visual={
                        <SchemaBlocks
                            provisioned={schemaSurface.provisionedCount}
                            unprovisioned={schemaSurface.unprovisionedCount}
                        />
                    }
                />

                <DashboardKpiCard
                    label={`Control-Plane Events (${windowLabel})`}
                    value={controlPlaneEvents.inWindow.toLocaleString()}
                    badge={{
                        label: `${controlPlaneEvents.today.toLocaleString()} today`,
                        tone: controlPlaneEvents.today > 0 ? 'accent' : 'neutral',
                    }}
                    meta="Schema, RBAC, users & token mutations"
                    visual={
                        <MiniAreaSparkline
                            values={controlPlaneEvents.dailyEvents}
                            ariaLabel="Control-plane events sparkline"
                            tone="blue"
                        />
                    }
                />

                <DashboardKpiCard
                    label="Active Tokens"
                    value={accessAndTokens.activeTokens.toLocaleString()}
                    badge={
                        accessAndTokens.expiringSoonTokens > 0
                            ? {
                                  label: `${accessAndTokens.expiringSoonTokens} expiring`,
                                  tone: 'warning',
                              }
                            : {
                                  label: `${accessAndTokens.roles} roles`,
                                  tone: 'success',
                              }
                    }
                    meta={`${accessAndTokens.totalUsers.toLocaleString()} users (${accessAndTokens.verifiedUsers} verified)`}
                    visual={
                        <TokenHealthPips
                            active={accessAndTokens.activeTokens}
                            expiringSoon={accessAndTokens.expiringSoonTokens}
                            inactive={accessAndTokens.expiredTokens + accessAndTokens.revokedTokens}
                        />
                    }
                />
            </div>

            {/* Row 2: Primary Analytics (Record Activity + Audit Sources Donut) */}
            <div className="mt-4 grid grid-cols-1 gap-4 lg:grid-cols-[minmax(0,1.65fr)_minmax(0,1fr)]">
                <RecordActivityChart data={recordActivity} />
                <AuditSourceDonut total={auditSources.total} slices={auditSources.slices} windowLabel={windowLabel} />
            </div>

            {/* Row 3: Secondary Insights (Resource Distribution + Audit Ledger Pulse) */}
            <div className="mt-4 grid grid-cols-1 gap-4 lg:grid-cols-2">
                <ResourceDistributionCard data={resourceDistribution} windowLabel={windowLabel} />
                <AuditLedgerPulseCard data={ledgerPulse} />
            </div>

            {/* Row 4: Bottom System Posture Strip */}
            <div className="mt-4 grid grid-cols-1 gap-4 md:grid-cols-3">
                <SystemPostureCard
                    title="Schema & Public Surface"
                    status={schemaStatus}
                    summary={`${schemaSurface.provisionedCount}/${schemaSurface.resources} resource tables provisioned · ${schemaSurface.fields} fields · ${schemaSurface.permissions} role grants.`}
                    meta={schemaMeta}
                    action={{ label: 'Open charter.toml →', href: '/console/config' }}
                />

                <SystemPostureCard
                    title="Access & Token Hygiene"
                    status={tokenStatus}
                    summary={tokenSummary}
                    meta={ssoMeta}
                    action={{ label: 'Manage tokens →', href: '/console/tokens' }}
                />

                <SystemPostureCard
                    title="Runtime & Telemetry"
                    status={runtimeStatus}
                    summary={runtimeSummary}
                    meta={runtimeMeta}
                    action={
                        posture.docsEnabled
                            ? { label: 'API Docs ↗', href: '/docs', external: true }
                            : { label: 'Inspect config →', href: '/console/config' }
                    }
                />
            </div>

            <CreateResourceDrawer open={newResourceOpen} onClose={() => setNewResourceOpen(false)} />
        </ConsoleLayout>
    );
}
