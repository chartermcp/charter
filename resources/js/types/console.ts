export interface SharedUser {
    id: string;
    name: string;
    email: string;
}

export interface ResourceSummary {
    name: string;
    readOnly: boolean;
    enabled: boolean;
}

export interface ConsoleCounts {
    resources: number;
    roles: number;
    users: number;
    tokens: number;
}

export type ConsoleLicenseStatus = 'licensed' | 'local' | 'missing' | 'unlicensed' | 'wrongHost' | 'unverified';

export interface ConsoleLicenseProps {
    status: ConsoleLicenseStatus;
    nag: boolean;
    message: string | null;
    host: string | null;
}

export interface ConsoleSharedProps {
    environment: string;
    adminRole: string;
    userRole: string;
    docsEnabled: boolean;
    revealSecrets: boolean;
    resources: ResourceSummary[];
    counts: ConsoleCounts;
    license: ConsoleLicenseProps | null;
}

export interface SharedPageProps {
    name: string;
    status?: string | null;
    auth: {
        user: SharedUser | null;
        authMode: 'password' | 'sso';
        allowSignup: boolean;
        ssoProviders: string[];
    };
    console: ConsoleSharedProps | null;
    [key: string]: unknown;
}

export interface FieldDto {
    id: string;
    name: string;
    fieldType: string;
    displayName: string | null;
    description: string | null;
    contentType: string | null;
    enumValues: string[] | null;
    relations: RelationConfigDto | null;
    sensitive: boolean;
    usedBy: string[];
    createdAt: string;
    updatedAt: string;
}

export interface RelationConfigDto {
    resource: string;
    type: string;
    on_delete?: string;
}

export interface BindingDto {
    fieldId: string;
    name: string;
    fieldType: string;
    displayName: string | null;
    description: string | null;
    contentType: string | null;
    enumValues: string[] | null;
    relations: RelationConfigDto | null;
    usedBy: string[];
    required: boolean;
    sortable: boolean;
    searchable: boolean;
    unique: boolean;
    sensitive: boolean;
    defaultValue: unknown;
    validations: Record<string, unknown> | null;
    generatedFrom: Record<string, unknown> | null;
    section: string | null;
    position: number | null;
}

export interface ResourceDetailDto {
    id: string;
    name: string;
    description: string | null;
    enabled: boolean;
    readOnly: boolean;
    allowAnonymousAccess: boolean;
    recordCount: number;
    createdAt: string;
    updatedAt: string;
}

export interface RoleDto {
    id: string;
    name: string;
    description: string | null;
    userCount: number;
    isAdmin: boolean;
    isAnonymous: boolean;
}

export interface PermissionRuleDto {
    id: string;
    roleId: string;
    resourceId: string;
    resourceName: string;
    action: 'create' | 'read' | 'update' | 'delete';
    fields: string[];
    filters: unknown;
    checks: unknown;
    description: string | null;
}

export interface UserRowDto {
    id: string;
    name: string;
    email: string;
    emailVerified: boolean;
    provider: string | null;
    roles: string[];
    activeTokens: number;
    status: 'active' | 'invited';
    createdAt: string;
}

export interface TokenDto {
    id: string;
    name: string;
    userId: string;
    userName: string;
    userEmail: string;
    expiresAt: string;
    revokedAt: string | null;
    createdAt: string;
    status: 'active' | 'expired' | 'revoked';
}

export interface LedgerEntryDto {
    id: string;
    action: string;
    actor: string;
    actorRoles: string[];
    objectType: string | null;
    objectId: string | null;
    objectLabel: string;
    source: string;
    summary: string;
    data: unknown;
    scope: unknown;
    context: unknown;
    occurredAt: string;
}

export interface PaginationMeta {
    page: number;
    perPage: number;
    total: number;
    lastPage: number;
}

export const SENSITIVE_MASK = '••••••••';

export interface RecordFieldMetaDto {
    name: string;
    fieldType: string;
    displayName: string | null;
    description: string | null;
    required: boolean;
    sortable: boolean;
    searchable: boolean;
    unique: boolean;
    sensitive: boolean;
    defaultValue: unknown;
    enumValues: string[];
    relationResource: string | null;
    relationType: string | null;
    writable: boolean;
    section: string | null;
    position: number | null;
}
