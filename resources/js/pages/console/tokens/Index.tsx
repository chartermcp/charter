import { router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { ConfirmDialog } from '../../../components/console/ConfirmDialog';
import { ConsoleButton } from '../../../components/console/ConsoleButton';
import { FilterInput } from '../../../components/console/FilterInput';
import { PageHeader } from '../../../components/console/PageHeader';
import { PaginationFooter } from '../../../components/console/PaginationFooter';
import { SegmentedControl } from '../../../components/console/SegmentedControl';
import { SegmentedTab } from '../../../components/console/SegmentedTab';
import { SlideOverDrawer } from '../../../components/console/SlideOverDrawer';
import { StatusPill } from '../../../components/console/StatusPill';
import { CheckIcon, CopyIcon, PlusIcon } from '../../../components/console/icons';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';
import type { PaginationMeta, SharedPageProps, TokenDto } from '../../../types/console';

interface UserOption {
    id: string;
    name: string;
    email: string;
}

type StatusTab = 'active' | 'all' | 'revoked';

interface Props {
    tokens: TokenDto[];
    pagination: PaginationMeta;
    filters: { status: StatusTab; search: string };
    counts: Record<StatusTab, number>;
    users: UserOption[];
    defaultTtl: number;
}

interface ViewParams {
    status: StatusTab;
    search: string;
    page: number;
    per_page: number;
}

function viewQuery({ status, search, page, per_page }: ViewParams): Record<string, string> {
    const query: Record<string, string> = {};
    if (status !== 'active') query.status = status;
    if (search.trim()) query.search = search.trim();
    if (page > 1) query.page = String(page);
    if (per_page !== 25) query.per_page = String(per_page);
    return query;
}

const TTL_PRESETS = [
    { label: '7 days', seconds: 7 * 86_400 },
    { label: '30 days', seconds: 30 * 86_400 },
    { label: '90 days', seconds: 90 * 86_400 },
    { label: '1 year', seconds: 365 * 86_400 },
];

export default function TokensIndex({ tokens, pagination, filters, counts, users, defaultTtl }: Props) {
    const page = usePage<SharedPageProps>();
    const flash = page.flash as { issuedToken?: unknown } | undefined;
    const flashedToken = typeof flash?.issuedToken === 'string' ? flash.issuedToken : null;
    // Filtering reloads the page props, which drops the flash that carried the new token.
    const [issuedToken, setIssuedToken] = useState(flashedToken);
    if (flashedToken && flashedToken !== issuedToken) {
        setIssuedToken(flashedToken);
    }

    const statusTab = filters.status;
    const [search, setSearch] = useState(filters.search);
    const [drawerOpen, setDrawerOpen] = useState(false);
    const [revokeTarget, setRevokeTarget] = useState<TokenDto | null>(null);
    const [revoking, setRevoking] = useState(false);
    const [copied, setCopied] = useState(false);

    const currentUserId = page.props.auth.user?.id;
    const defaultOwnerId =
        (currentUserId && users.some((user) => user.id === currentUserId) ? currentUserId : users[0]?.id) ?? '';

    const form = useForm({
        user_id: defaultOwnerId,
        name: '',
        ttl_seconds: defaultTtl,
    });

    const currentView: ViewParams = {
        status: statusTab,
        search: filters.search,
        page: pagination.page,
        per_page: pagination.perPage,
    };

    const navigate = (overrides: Partial<ViewParams>) => {
        router.get('/console/tokens', viewQuery({ ...currentView, search, ...overrides }), {
            only: ['tokens', 'pagination', 'filters', 'counts'],
            preserveState: true,
            preserveScroll: true,
            replace: true,
        });
    };

    const setStatusTab = (status: StatusTab) => navigate({ status, page: 1 });

    useEffect(() => {
        if (search.trim() === filters.search) {
            return;
        }
        const timer = window.setTimeout(() => navigate({ search, page: 1 }), 260);
        return () => window.clearTimeout(timer);
    }, [search]);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.post('/console/tokens', {
            preserveScroll: true,
            onSuccess: () => {
                setDrawerOpen(false);
                setSearch('');
                form.setData('name', '');
            },
        });
    };

    const confirmRevoke = () => {
        if (!revokeTarget) {
            return;
        }
        setRevoking(true);
        const query = new URLSearchParams(viewQuery(currentView)).toString();
        router.delete(`/console/tokens/${revokeTarget.id}${query ? `?${query}` : ''}`, {
            preserveScroll: true,
            onSuccess: () => setIssuedToken(null),
            onFinish: () => {
                setRevoking(false);
                setRevokeTarget(null);
            },
        });
    };

    const copyIssuedToken = () => {
        if (!issuedToken) {
            return;
        }
        void navigator.clipboard?.writeText(issuedToken);
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1800);
    };

    return (
        <ConsoleLayout
            title="API Tokens"
            breadcrumbs={[{ label: 'Access Control' }, { label: 'API Tokens' }]}
            topBarActions={
                <ConsoleButton
                    variant="primary"
                    size="sm"
                    onClick={() => {
                        form.setData('user_id', defaultOwnerId);
                        setDrawerOpen(true);
                    }}
                >
                    <PlusIcon className="size-3.5" />
                    Issue token
                </ConsoleButton>
            }
        >
            <PageHeader
                title="API Tokens"
                subtitle="Signed PASETO v4 bearer tokens backed by revocable records. Plaintext values are only shown once on creation."
            />

            {issuedToken && (
                <div className="mt-5 rounded-[12px] border border-warning/40 bg-warning/10 p-4">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                        <div>
                            <p className="text-[13.5px] font-semibold text-foreground">Copy your new API token now</p>
                            <p className="text-[12.5px] text-muted">
                                Charter does not store the plaintext token. You will not be able to see it again.
                            </p>
                        </div>
                        <ConsoleButton variant="secondary" size="sm" onClick={copyIssuedToken}>
                            {copied ? (
                                <CheckIcon className="size-3.5 text-success" />
                            ) : (
                                <CopyIcon className="size-3.5" />
                            )}
                            {copied ? 'Copied' : 'Copy token'}
                        </ConsoleButton>
                    </div>
                    <pre className="mt-3 overflow-x-auto rounded-[8px] border border-line bg-code-bg p-3 font-mono text-[12px] text-foreground">
                        {issuedToken}
                    </pre>
                </div>
            )}

            <div className="mt-5 flex flex-wrap items-center justify-between gap-3">
                <SegmentedControl>
                    <SegmentedTab
                        label="Active"
                        count={counts.active}
                        active={statusTab === 'active'}
                        onClick={() => setStatusTab('active')}
                    />
                    <SegmentedTab
                        label="Revoked / Expired"
                        count={counts.revoked}
                        active={statusTab === 'revoked'}
                        onClick={() => setStatusTab('revoked')}
                    />
                    <SegmentedTab
                        label="All"
                        count={counts.all}
                        active={statusTab === 'all'}
                        onClick={() => setStatusTab('all')}
                    />
                </SegmentedControl>

                <FilterInput
                    value={search}
                    onChange={setSearch}
                    placeholder="Filter tokens..."
                    className="w-full sm:w-64"
                />
            </div>

            <div className="mt-5 overflow-hidden rounded-[14px] border border-line bg-surface">
                {tokens.length === 0 ? (
                    <div className="px-6 py-14 text-center text-[13.5px] text-muted">No tokens in this view.</div>
                ) : (
                    <>
                        <div className="overflow-x-auto">
                            <table className="w-full border-collapse text-left text-[13.5px]">
                                <thead>
                                    <tr className="border-b border-line bg-surface-subtle text-[11.5px] font-medium tracking-[0.02em] text-faint uppercase">
                                        <th className="py-2.5 pl-4 pr-3 font-medium">Token</th>
                                        <th className="py-2.5 pr-3 font-medium">Owner</th>
                                        <th className="py-2.5 pr-3 font-medium">Status</th>
                                        <th className="py-2.5 pr-3 font-medium">Expires</th>
                                        <th className="py-2.5 pr-4 text-right font-medium">Action</th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {tokens.map((token) => (
                                        <tr key={token.id} className="border-b border-line last:border-b-0">
                                            <td className="py-3 pl-4 pr-3">
                                                <p className="font-medium text-foreground">{token.name}</p>
                                                <p className="font-mono text-[11.5px] text-faint">{token.id}</p>
                                            </td>
                                            <td className="py-3 pr-3">
                                                <p className="text-foreground">{token.userName}</p>
                                                <p className="font-mono text-[12px] text-muted">{token.userEmail}</p>
                                            </td>
                                            <td className="py-3 pr-3 whitespace-nowrap">
                                                <StatusPill
                                                    label={token.status}
                                                    tone={
                                                        token.status === 'active'
                                                            ? 'enabled'
                                                            : token.status === 'expired'
                                                              ? 'warning'
                                                              : 'disabled'
                                                    }
                                                    dot={token.status === 'active'}
                                                />
                                            </td>
                                            <td className="py-3 pr-3 whitespace-nowrap font-mono text-[12px] text-muted">
                                                {token.expiresAt.slice(0, 10)}
                                            </td>
                                            <td className="py-3 pr-4 text-right whitespace-nowrap">
                                                {token.status === 'active' ? (
                                                    <ConsoleButton
                                                        variant="danger"
                                                        size="sm"
                                                        onClick={() => setRevokeTarget(token)}
                                                    >
                                                        Revoke
                                                    </ConsoleButton>
                                                ) : (
                                                    <span className="text-[12px] text-faint">—</span>
                                                )}
                                            </td>
                                        </tr>
                                    ))}
                                </tbody>
                            </table>
                        </div>

                        <PaginationFooter
                            page={pagination.page}
                            perPage={pagination.perPage}
                            total={pagination.total}
                            lastPage={pagination.lastPage}
                            noun="tokens"
                            onPageChange={(nextPage) => navigate({ page: nextPage })}
                            onPerPageChange={(nextPerPage) => navigate({ per_page: nextPerPage, page: 1 })}
                        />
                    </>
                )}
            </div>

            <SlideOverDrawer
                open={drawerOpen}
                onClose={() => setDrawerOpen(false)}
                title="Issue API token"
                subtitle="Tokens inherit the roles currently assigned to the selected user."
                footer={
                    <>
                        <span />
                        <div className="flex items-center gap-2">
                            <ConsoleButton variant="secondary" size="sm" onClick={() => setDrawerOpen(false)}>
                                Cancel
                            </ConsoleButton>
                            <ConsoleButton
                                variant="primary"
                                size="sm"
                                type="submit"
                                form="issue-token-form"
                                processing={form.processing}
                            >
                                Issue token
                            </ConsoleButton>
                        </div>
                    </>
                }
            >
                <form id="issue-token-form" onSubmit={submit} className="space-y-4">
                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">User</span>
                        <select
                            value={form.data.user_id}
                            onChange={(event) => form.setData('user_id', event.target.value)}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                        >
                            {users.map((user) => (
                                <option key={user.id} value={user.id}>
                                    {user.name} ({user.email})
                                </option>
                            ))}
                        </select>
                        {form.errors.user_id && (
                            <span className="block text-[12px] text-danger">{form.errors.user_id}</span>
                        )}
                    </label>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Token name</span>
                        <input
                            type="text"
                            required
                            value={form.data.name}
                            onChange={(event) => form.setData('name', event.target.value)}
                            placeholder="ci-deploy-bot"
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                        />
                        {form.errors.name && <span className="block text-[12px] text-danger">{form.errors.name}</span>}
                    </label>

                    <label className="block space-y-1.5 text-[13px]">
                        <span className="font-medium text-soft">Lifetime</span>
                        <select
                            value={form.data.ttl_seconds}
                            onChange={(event) => form.setData('ttl_seconds', Number(event.target.value))}
                            className="focus-ring h-9 w-full rounded-[9px] border border-line-strong bg-input-bg px-3 text-[13.5px] text-foreground"
                        >
                            {TTL_PRESETS.map((preset) => (
                                <option key={preset.seconds} value={preset.seconds}>
                                    {preset.label}
                                </option>
                            ))}
                            {!TTL_PRESETS.some((preset) => preset.seconds === defaultTtl) && (
                                <option value={defaultTtl}>Default ({defaultTtl}s)</option>
                            )}
                        </select>
                    </label>
                </form>
            </SlideOverDrawer>

            <ConfirmDialog
                open={Boolean(revokeTarget)}
                onClose={() => setRevokeTarget(null)}
                onConfirm={confirmRevoke}
                title="Revoke API token?"
                targetLabel={revokeTarget ? `${revokeTarget.name} (${revokeTarget.userEmail})` : ''}
                description="Any API or MCP client using this bearer token will immediately receive 401 Unauthorized."
                confirmLabel="Revoke access"
                processing={revoking}
            />
        </ConsoleLayout>
    );
}
