export type DashboardWindow = '24h' | '7d' | '30d' | '90d';

export interface DashboardKpis {
    liveRecords: {
        total: number;
        addedInWindow: number;
        resourceCount: number;
        dailyCreated: number[];
    };
    schemaSurface: {
        resources: number;
        fields: number;
        bindings: number;
        permissions: number;
        provisionedCount: number;
        unprovisionedCount: number;
    };
    controlPlaneEvents: {
        inWindow: number;
        today: number;
        dailyEvents: number[];
    };
    accessAndTokens: {
        activeTokens: number;
        expiringSoonTokens: number;
        expiredTokens: number;
        revokedTokens: number;
        totalUsers: number;
        verifiedUsers: number;
        ssoUsers: number;
        roles: number;
        nextExpiringToken: {
            name: string;
            daysRemaining: number;
        } | null;
    };
}

export interface ActivitySeriesMeta {
    key: string;
    label: string;
    tone: 'accent' | 'blue' | 'muted';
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
    series: ActivitySeriesMeta[];
    buckets: ActivityBucket[];
}

export interface AuditSourceSlice {
    source: 'console' | 'mcp' | 'cli' | 'api';
    label: string;
    count: number;
    percentage: number;
    topAction: string | null;
}

export interface ResourceDistributionItem {
    name: string;
    href: string;
    totalRecords: number;
    addedInWindow: number;
    fieldBindings: number;
    provisioned: boolean;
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

export interface LedgerPulseEntry {
    id: string;
    action: string;
    objectLabel: string;
    source: string;
    category: 'schema' | 'access' | 'tokens';
    relativeTime: string;
    occurredAt: string;
}

export interface AuditLedgerPulseData {
    days: LedgerPulseDay[];
    recent: LedgerPulseEntry[];
}

export interface SystemPostureData {
    appEnv: string;
    version: string;
    authMode: string;
    ssoProviders: string[];
    signupEnabled: boolean;
    docsEnabled: boolean;
    openapiEnabled: boolean;
    otelEnabled: boolean;
}

export interface DashboardPageProps {
    window: DashboardWindow;
    windowLabel: string;
    kpis: DashboardKpis;
    recordActivity: RecordActivityData;
    auditSources: {
        total: number;
        slices: AuditSourceSlice[];
    };
    resourceDistribution: ResourceDistributionData;
    ledgerPulse: AuditLedgerPulseData;
    posture: SystemPostureData;
}
