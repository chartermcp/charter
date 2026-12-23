import { Link } from '@inertiajs/react';

import { PlusIcon, XIcon } from '../console/icons';
import type { AssistantConversationSummary } from './types';

interface Props {
    conversations: AssistantConversationSummary[];
    activeId: string | null;
    running: boolean;
    hrefFor: (id: string) => string;
    /** Left out when no conversation could be started. */
    onNew?: () => void;
    onDelete: (conversation: { id: string; title: string }) => void;
}

export function ConversationList({ conversations, activeId, running, hrefFor, onNew, onDelete }: Props) {
    return (
        <aside
            aria-label="Conversations"
            className="flex max-h-48 min-h-0 flex-col border-b border-line bg-surface-subtle lg:max-h-none lg:border-r lg:border-b-0"
        >
            <div className="flex min-h-[49px] items-center justify-between gap-2 border-b border-line px-3 py-2.5">
                <h2 className="text-[11px] font-semibold tracking-[0.08em] text-faint uppercase">Conversations</h2>
                {onNew && (
                    <button
                        type="button"
                        onClick={onNew}
                        className="focus-ring inline-flex h-7 items-center gap-1 rounded-[7px] border border-line bg-surface px-2 text-[12px] font-medium text-foreground transition-colors hover:border-line-strong"
                    >
                        <PlusIcon aria-hidden className="size-3" />
                        New
                    </button>
                )}
            </div>
            <nav className="min-h-0 flex-1 overflow-y-auto p-2" aria-label="Saved conversations">
                {conversations.length === 0 ? (
                    <p className="px-2 py-6 text-center text-[12.5px] text-muted">No conversations yet.</p>
                ) : (
                    <ul className="space-y-0.5">
                        {conversations.map((item) => {
                            const active = item.id === activeId;
                            const title = item.title.trim() || 'Untitled conversation';
                            return (
                                <li key={item.id} className="group relative">
                                    <Link
                                        href={hrefFor(item.id)}
                                        preserveScroll
                                        title={title}
                                        aria-current={active ? 'page' : undefined}
                                        aria-disabled={running || undefined}
                                        onClick={(event) => {
                                            if (running) {
                                                event.preventDefault();
                                            }
                                        }}
                                        className={`focus-ring block rounded-[8px] py-2 pr-10 pl-2.5 text-[13px] leading-[18px] transition-colors ${
                                            active
                                                ? 'bg-surface font-medium text-foreground shadow-[0_1px_2px_rgba(24,18,31,0.05)]'
                                                : 'text-muted hover:bg-surface/70 hover:text-foreground'
                                        } ${running && !active ? 'cursor-not-allowed' : ''}`}
                                    >
                                        <span className="block truncate">{title}</span>
                                        <span className="mt-0.5 block font-mono text-[10.5px] leading-[15px] font-normal text-faint">
                                            {item.updatedAt.slice(0, 10)}
                                        </span>
                                    </Link>
                                    <button
                                        type="button"
                                        aria-label={`Delete conversation ${title}`}
                                        title="Delete conversation"
                                        disabled={running}
                                        onClick={() => onDelete({ id: item.id, title })}
                                        className={`focus-ring absolute top-1/2 right-1 flex size-8 -translate-y-1/2 items-center justify-center rounded-[6px] text-faint transition-[color,background-color,opacity] group-hover:opacity-100 hover:bg-danger/10 hover:text-danger focus-visible:opacity-100 disabled:pointer-events-none disabled:text-faint/40 pointer-coarse:opacity-100 ${
                                            active ? '' : 'opacity-0 group-focus-within:opacity-100'
                                        }`}
                                    >
                                        <XIcon aria-hidden className="size-3.5" />
                                    </button>
                                </li>
                            );
                        })}
                    </ul>
                )}
            </nav>
        </aside>
    );
}
