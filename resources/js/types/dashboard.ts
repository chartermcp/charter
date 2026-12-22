export type DashboardWindow = '24h' | '7d' | '30d' | '90d';

export interface DashboardResource {
    name: string;
    href: string;
    recordCount: number;
    fieldCount: number;
    provisioned: boolean;
    enabled: boolean;
    readOnly: boolean;
    allowAnonymousAccess: boolean;
}

export interface DashboardTotals {
    resources: number;
    records: number;
    activeTokens: number;
}

export interface AttentionItem {
    kind: 'expiringTokens' | 'noActiveTokens' | 'missingTable' | 'disabledResource';
    message: string;
    href: string;
    linkLabel: string;
}

export interface RecentChange {
    id: string;
    action: string;
    objectLabel: string;
    actor: string;
    source: string;
    relativeTime: string;
    occurredAt: string;
}

export interface SetupProgress {
    hasResource: boolean;
    hasFieldsAttached: boolean;
    hasPermission: boolean;
    hasActiveToken: boolean;
}

export interface ConnectionDetails {
    baseUrl: string;
    docsEnabled: boolean;
    openapiEnabled: boolean;
}

export interface RecordsKpi {
    total: number;
    addedInWindow: number;
    resourceCount: number;
    deltaLabel: string;
}

export interface ResourcesKpi {
    total: number;
    fields: number;
    fieldsMeta: string;
}

export interface AuditEntriesKpi {
    inWindow: number;
    today: number;
    meta: string;
}

export interface NextExpiringToken {
    name: string;
    expiresOn: string;
}

export interface ActiveTokensKpi {
    total: number;
    expiringSoon: number;
    nextExpiring: NextExpiringToken | null;
}

export interface DashboardKpis {
    records: RecordsKpi;
    resources: ResourcesKpi;
    auditEntries: AuditEntriesKpi;
    activeTokens: ActiveTokensKpi;
}

export interface ActivitySeries {
    key: string;
    label: string;
}

export interface ActivityBucket {
    key: string;
    label: string;
    tooltipLabel: string;
    total: number;
    series: Record<string, number>;
}

export interface RecordActivityData {
    subtitle: string;
    periodTotal: number;
    series: ActivitySeries[];
    buckets: ActivityBucket[];
}

export interface AuditSourceSlice {
    source: 'console' | 'mcp' | 'cli' | 'api';
    label: string;
    count: number;
    percentage: number;
    topAction: string | null;
}

export interface AuditSourcesData {
    total: number;
    slices: AuditSourceSlice[];
}

export interface ResourceDistributionItem {
    name: string;
    href: string;
    totalRecords: number;
    addedInWindow: number;
    fieldBindings: number;
}

export interface ResourceDistributionData {
    items: ResourceDistributionItem[];
    totalBindings: number;
    totalResources: number;
}

export interface LedgerPulseDay {
    date: string;
    label: string;
    schema: number;
    access: number;
    tokens: number;
}

export interface AuditLedgerPulseData {
    days: LedgerPulseDay[];
}

export interface DashboardPageProps {
    window: DashboardWindow;
    resources: DashboardResource[];
    totals: DashboardTotals;
    attention: AttentionItem[];
    recentChanges: RecentChange[];
    setup: SetupProgress;
    connection: ConnectionDetails;
    kpis: DashboardKpis;
    recordActivity: RecordActivityData;
    auditSources: AuditSourcesData;
    resourceDistribution: ResourceDistributionData;
    ledgerPulse: AuditLedgerPulseData;
}
