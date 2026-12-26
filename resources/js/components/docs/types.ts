export type DocsActionLink = {
    id: string;
    label: string;
    method: string;
    path: string;
    summary: string;
    href: string;
};

export type DocsNavGroup = {
    id: string;
    label: string;
    href: string;
    object: boolean;
    actions: DocsActionLink[];
};

export type DocsNavResource = {
    name: string;
    label: string;
    readOnly: boolean;
    href: string;
    actions: DocsActionLink[];
    fields: string[];
};

export type DocsNav = {
    authentication: DocsNavGroup;
    user: DocsNavGroup;
    resources: DocsNavResource[];
    spec: { json: string; yaml: string } | null;
};

export type DocsParameter = {
    name: string;
    description: string;
    schema?: string;
    in?: string;
};

export type DocsListFilter = {
    field: string;
    type: string;
    operators: string[];
    sensitive: boolean;
    enumValues: string[];
    relationResource: string | null;
};

export type DocsAction = {
    id: string;
    label: string;
    method: string;
    path: string;
    summary: string;
    description: string;
    href: string;
    parameters: DocsParameter[];
    filters: DocsListFilter[];
    request: { curl: string; body: string | null };
    requestAttributes: DocsField[];
    response: { status: number; body: string | null };
    returns: { summary: string; rows: DocsReturnRow[] };
    errors: string[];
};

export type DocsField = {
    name: string;
    type: string;
    required: boolean;
    sensitive?: boolean;
    description: string | null;
    enumValues: string[];
    relationResource: string | null;
    searchable: boolean;
    writable: boolean;
};

export type DocsParent = {
    id: string;
    index: string | null;
    label: string;
    href: string;
};

export type DocsOverviewSection = {
    id: string;
    index: string;
    label: string;
    intro: string;
    href: string;
    actions: DocsActionLink[];
    resources: {
        name: string;
        label: string;
        description: string | null;
        readOnly: boolean;
        href: string;
    }[];
};

export type DocsIndexProps = {
    nav: DocsNav;
    baseUrl: string;
    description: string;
    sections: DocsOverviewSection[];
    spec: { json: string; yaml: string } | null;
};

export type DocsSectionObject = {
    title: string;
    summary: string;
    status: number;
    fields: DocsField[];
    example: string;
};

export type DocsSectionProps = {
    nav: DocsNav;
    section: {
        id: string;
        index: string;
        label: string;
        intro: string;
        href: string;
    };
    object: DocsSectionObject | null;
    actions: DocsActionLink[];
};

export type DocsReturnRow = {
    attribute: string;
    type: string;
    required: boolean;
};

export type DocsShowProps = {
    nav: DocsNav;
    resource: {
        name: string;
        label: string;
        singular: string;
        objectTitle: string;
        description: string | null;
        readOnly: boolean;
        anonymous: boolean;
        href: string;
        fields: DocsField[];
        returns: DocsReturnRow[];
        example: string;
    };
    actions: DocsActionLink[];
};

export type DocsActionProps = {
    nav: DocsNav;
    parent: DocsParent;
    action: DocsAction;
};

export type DocsErrorField = {
    name: string;
    type: string;
    required: boolean;
    description: string | null;
};

export type DocsErrorStatus = {
    code: string;
    title: string;
    summary: string;
    example: string;
};

export type DocsErrorsProps = {
    nav: DocsNav;
    fields: DocsErrorField[];
    statuses: DocsErrorStatus[];
};

export type DocsActive = {
    group: 'overview' | 'authentication' | 'user' | 'resource' | 'errors';
    name?: string;
    action?: string;
};
