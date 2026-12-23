import { router } from '@inertiajs/react';
import { type KeyboardEvent, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';

import { ChatTurn } from './ChatTurn';
import { ConversationList } from './ConversationList';
import { DeleteConversationDialog } from './DeleteConversationDialog';
import { currentActivity } from './describe';
import { providerLabel } from './KeyManager';
import { type KeyGroup, KeyPicker } from './KeyPicker';
import { MissingKeyNotice, MissingKeyPanel } from './MissingKey';
import {
    csrfHeaders,
    errorMessageFromPayload,
    errorMessageFromResponse,
    parseJson,
    readSseStream,
    recordStop,
    STOP_TIMEOUT,
} from './stream';
import { TurnedOffNotice, TurnedOffPanel } from './TurnedOff';
import { applyStreamEvent, GENERIC_FAILURE, runningMessage, settle, userMessage } from './turn';
import type { AssistantChatProps, AssistantConversation, ChatMessage } from './types';

interface Props extends AssistantChatProps {
    pageUrl: string;
}

interface LiveRun {
    controller: AbortController;
    stopping: boolean;
    /** Where the run is stored, known once the response starts. */
    stored: { conversationId: string; runId: string } | null;
}

const FINISHED_STATUS: Record<ChatMessage['status'], string> = {
    running: '',
    completed: 'Assistant finished its answer.',
    stopped: 'Assistant stopped.',
    failed: 'Assistant could not finish its answer.',
    awaiting_approval: 'Assistant is waiting for approval.',
};

function signature(conversation: AssistantConversation | null): string {
    const last = conversation?.messages.at(-1);
    return conversation
        ? [conversation.id, conversation.messages.length, last?.id, last?.status, last?.content.length].join('|')
        : '';
}

export function AssistantChat({
    available,
    missingCredential,
    unavailableReason,
    envOverride,
    providers,
    keys,
    conversations,
    conversation,
    selectedConversationId,
    streamUrl,
    conversationDeleteUrl,
    settingsUrl,
    pageUrl,
}: Props) {
    const currentId = conversation?.id ?? selectedConversationId ?? null;

    const [messages, setMessages] = useState<ChatMessage[]>(() => conversation?.messages ?? []);
    const [draft, setDraft] = useState('');
    const [running, setRunning] = useState(false);
    const [stopping, setStopping] = useState(false);
    const [sendError, setSendError] = useState<string | null>(null);
    const [activeId, setActiveId] = useState<string | null>(currentId);
    const [selection, setSelection] = useState(() => selectionFor(currentId));
    const [deletingId, setDeletingId] = useState<string | null>(null);
    const [confirmDelete, setConfirmDelete] = useState<{ id: string; title: string } | null>(null);
    // Keeps expanded rows open when a finished live turn is replaced by its stored copy.
    const [threadKey, setThreadKey] = useState(0);

    const runRef = useRef<LiveRun | null>(null);
    const mountedRef = useRef(true);
    const scrollRef = useRef<HTMLDivElement>(null);
    const composerRef = useRef<HTMLTextAreaElement>(null);
    const followRef = useRef(true);
    const loadedRef = useRef({ id: currentId, signature: signature(conversation) });
    const finishedRunRef = useRef<{ conversationId: string; durationMs: number } | null>(null);
    const historyIndexRef = useRef<number | null>(null);
    const savedDraftRef = useRef('');
    const caretToEndRef = useRef(false);

    const availableKeys = useMemo(() => keys.filter((key) => key.available && key.enabled), [keys]);
    const keyGroup = (label: string, scope: 'user' | 'system'): KeyGroup => ({
        label,
        options: availableKeys
            .filter((key) => key.scope === scope)
            .map((key) => ({
                value: `key:${key.id}`,
                name: key.name,
                provider: providerLabel(providers, key.provider),
                isDefault: key.isDefault,
            })),
    });
    const keyGroups: KeyGroup[] = [
        { options: [{ value: '', name: envOverride ? 'Default provider' : 'Automatic' }] },
        ...(envOverride ? [] : [keyGroup('Your keys', 'user'), keyGroup('System keys', 'system')]),
        {
            label: 'Deployment credentials',
            options: providers.map((provider) => ({ value: `provider:${provider.name}`, name: provider.label })),
        },
    ].filter((group) => group.options.length > 0);

    // Past conversations stay open to read, but nothing can be sent.
    const turnedOff = !available && !missingCredential;
    const readOnly = turnedOff || missingCredential;

    const conversationsUrl = conversationDeleteUrl.replace(/\/+$/, '');
    const hrefFor = (id: string) => `${pageUrl}?conversation=${encodeURIComponent(id)}`;

    function selectionFor(id: string | null): string {
        const summary = conversations.find((item) => item.id === id);
        if (!envOverride && keys.some((key) => key.id === summary?.keyId && key.available && key.enabled)) {
            return `key:${summary?.keyId}`;
        }
        // Only a deployment run selects its provider: a missing stored key falls back to Automatic.
        return summary?.keySource === 'environment' && providers.some((item) => item.name === summary.provider)
            ? `provider:${summary.provider}`
            : '';
    }

    useEffect(() => {
        const next = { id: currentId, signature: signature(conversation) };
        const loaded = loadedRef.current;
        if (runRef.current || (next.id === loaded.id && next.signature === loaded.signature)) {
            return;
        }
        loadedRef.current = next;

        const finished = finishedRunRef.current;
        const ownRun = finished !== null && finished.conversationId === next.id;
        finishedRunRef.current = null;
        const stored: ChatMessage[] = conversation?.messages ?? [];
        // The stored copy may not know how long the run took, but this page just measured it.
        setMessages(
            stored.map((message, index) =>
                ownRun && index === stored.length - 1 && message.role === 'assistant' && message.durationMs === null
                    ? { ...message, durationMs: finished.durationMs }
                    : message,
            ),
        );
        setActiveId(next.id);
        historyIndexRef.current = null;
        if (!ownRun) {
            followRef.current = true;
            setThreadKey((key) => key + 1);
            setSendError(null);
            setSelection(selectionFor(next.id));
        }
        // Selection defaults only need to follow the loaded conversation.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [conversation, currentId]);

    useEffect(() => {
        const valid =
            selection === '' ||
            availableKeys.some((key) => `key:${key.id}` === selection) ||
            providers.some((provider) => `provider:${provider.name}` === selection);
        if (!valid) {
            setSelection('');
        }
    }, [selection, availableKeys, providers]);

    useEffect(() => {
        const element = scrollRef.current;
        if (element && followRef.current) {
            element.scrollTop = element.scrollHeight;
        }
    }, [messages, sendError]);

    useEffect(() => {
        mountedRef.current = true;
        return () => {
            mountedRef.current = false;
            runRef.current?.controller.abort();
        };
    }, []);

    useLayoutEffect(() => {
        if (!caretToEndRef.current) {
            return;
        }
        caretToEndRef.current = false;
        const field = composerRef.current;
        if (field) {
            field.setSelectionRange(field.value.length, field.value.length);
        }
    }, [draft]);

    /** After a run that was not stored in full, refresh the list but keep the turn on screen. */
    const refreshList = (id: string | null) => {
        const only = ['conversations', 'keys'];
        if (id === null) {
            router.reload({ only });
        } else {
            router.get(hrefFor(id), {}, { only, preserveState: true, preserveScroll: true, replace: true });
        }
    };

    const openStored = (id: string) => {
        if (id === currentId) {
            router.reload({ only: ['conversations', 'conversation', 'selectedConversationId', 'keys'] });
        } else {
            router.get(hrefFor(id), {}, { preserveState: true, preserveScroll: true, replace: true });
        }
    };

    const send = async () => {
        const question = draft.trim();
        if (!question || !available || runRef.current) {
            return;
        }

        const controller = new AbortController();
        const run: LiveRun = { controller, stopping: false, stored: null };
        runRef.current = run;
        followRef.current = true;
        historyIndexRef.current = null;
        setRunning(true);
        setSendError(null);
        setDraft('');

        const startedAt = performance.now();
        const replyId = `live-${startedAt}`;
        const questionId = `question-${startedAt}`;
        let conversationId = activeId;
        let reply = runningMessage(replyId);
        let accepted = false;

        // A conversation opened or started meanwhile no longer holds this reply, so late updates do nothing.
        const show = (next: ChatMessage) => {
            reply = next;
            setMessages((previous) => previous.map((message) => (message.id === replyId ? next : message)));
        };

        setMessages((previous) => [...previous, userMessage(questionId, question), reply]);

        try {
            const response = await fetch(streamUrl, {
                method: 'POST',
                credentials: 'same-origin',
                headers: csrfHeaders(),
                signal: controller.signal,
                body: JSON.stringify({
                    message: question,
                    conversation_id: conversationId,
                    key_id: !envOverride && selection.startsWith('key:') ? selection.slice(4) : null,
                    provider: selection.startsWith('provider:')
                        ? selection.slice(9)
                        : (keys.find((key) => `key:${key.id}` === selection)?.provider ?? null),
                }),
            });

            if (!response.ok) {
                throw new Error(await errorMessageFromResponse(response));
            }
            if (!response.body || !response.headers.get('content-type')?.includes('text/event-stream')) {
                throw new Error('Assistant returned an unexpected response. Reload the page and try again.');
            }
            accepted = true;

            const storedId = response.headers.get('x-assistant-conversation');
            const runId = response.headers.get('x-assistant-run');
            conversationId = storedId ?? conversationId;
            run.stored = storedId && runId ? { conversationId: storedId, runId } : null;
            if (run.stopping) {
                void closeRun(run);
            }

            await readSseStream(response.body, ({ event, data }) => {
                if (controller.signal.aborted) {
                    return;
                }
                const payload = parseJson(data);
                const type = event === 'message' && typeof payload?.type === 'string' ? payload.type : event;
                show(applyStreamEvent(reply, type, payload));
            });
            show(
                settle(
                    reply,
                    controller.signal.aborted ? 'stopped' : 'failed',
                    controller.signal.aborted ? null : 'The connection closed before Assistant finished.',
                    performance.now() - startedAt,
                ),
            );
        } catch (error) {
            const elapsed = performance.now() - startedAt;
            const reason = errorMessageFromPayload(
                { message: error instanceof Error ? error.message : '' },
                GENERIC_FAILURE,
            );
            if (controller.signal.aborted) {
                show(settle(reply, 'stopped', null, elapsed));
            } else if (accepted) {
                show(settle(reply, 'failed', 'The connection was lost before Assistant finished.', elapsed));
            } else {
                // Nothing was saved, so hand the question back for another try.
                setMessages((previous) =>
                    previous.filter((message) => message.id !== replyId && message.id !== questionId),
                );
                setDraft((current) => current || question);
                setSendError(reason);
            }
        }

        // `New` and unmounting release the run first; what follows belongs to the visible conversation only.
        if (runRef.current !== run || !mountedRef.current) {
            return;
        }
        runRef.current = null;
        setRunning(false);
        setStopping(false);
        setActiveId(conversationId);

        if (reply.status === 'completed' && conversationId) {
            finishedRunRef.current = { conversationId, durationMs: reply.durationMs ?? 0 };
            openStored(conversationId);
        } else {
            refreshList(conversationId);
        }
    };

    /** Record the stop while the run can still be found, then close the stream, which cancels it. */
    const closeRun = async ({ controller, stored }: LiveRun) => {
        if (stored) {
            await recordStop(`${conversationsUrl}/${encodeURIComponent(stored.conversationId)}`, stored.runId);
        }
        controller.abort();
    };

    const stopRun = (run: LiveRun) => {
        if (run.stopping) {
            return;
        }
        run.stopping = true;
        if (run.stored) {
            void closeRun(run);
        } else {
            // `send` closes the run once the response names it, unless the server never answers.
            setTimeout(() => {
                if (!run.stored) {
                    run.controller.abort();
                }
            }, STOP_TIMEOUT);
        }
    };

    const stop = () => {
        if (runRef.current) {
            setStopping(true);
            stopRun(runRef.current);
        }
        composerRef.current?.focus();
    };

    const clearThread = () => {
        if (runRef.current) {
            stopRun(runRef.current);
            runRef.current = null;
        }
        finishedRunRef.current = null;
        loadedRef.current = { id: null, signature: '' };
        setRunning(false);
        setStopping(false);
        setMessages([]);
        setActiveId(null);
        setSelection('');
        setSendError(null);
        setThreadKey((key) => key + 1);
        historyIndexRef.current = null;
    };

    const showDraft = (text: string) => {
        caretToEndRef.current = true;
        setDraft(text);
    };

    const recallPrompt = (event: KeyboardEvent<HTMLTextAreaElement>): boolean => {
        const prompts = messages.filter((message) => message.role === 'user').map((message) => message.content);
        if (prompts.length === 0) {
            return false;
        }

        const field = event.currentTarget;
        const index = historyIndexRef.current;
        const atStart = field.selectionStart === 0 && field.selectionEnd === 0;

        if (event.key === 'ArrowUp') {
            if (index === null && !atStart) {
                return false;
            }
            if (index === null) {
                savedDraftRef.current = draft;
            }
            const next = index === null ? prompts.length - 1 : Math.max(0, index - 1);
            historyIndexRef.current = next;
            showDraft(prompts[next] ?? '');
            return true;
        }

        if (index === null) {
            return false;
        }
        if (index < prompts.length - 1) {
            historyIndexRef.current = index + 1;
            showDraft(prompts[index + 1] ?? '');
        } else {
            historyIndexRef.current = null;
            showDraft(savedDraftRef.current);
        }
        return true;
    };

    const startNewConversation = () => {
        clearThread();
        setDraft('');
        router.get(pageUrl, {}, { preserveState: true, preserveScroll: true });
        composerRef.current?.focus();
    };

    const deleteConversation = (id: string) => {
        setDeletingId(id);
        const viewing = activeId;
        router.delete(`${conversationsUrl}/${encodeURIComponent(id)}`, {
            preserveScroll: true,
            preserveState: true,
            onSuccess: () => {
                if (id === viewing) {
                    clearThread();
                } else if (viewing) {
                    // The server redirects to the empty chat, so reopen the conversation that was on screen.
                    router.get(hrefFor(viewing), {}, { preserveState: true, preserveScroll: true, replace: true });
                }
            },
            onFinish: () => {
                setDeletingId(null);
                setConfirmDelete(null);
            },
        });
    };

    const last = messages.at(-1);
    const announcement = !last || last.role === 'user' || !last.id.startsWith('live-') ? '' : liveStatus(last);
    const title =
        conversations.find((item) => item.id === activeId)?.title.trim() ||
        (activeId ? 'Untitled conversation' : 'New conversation');

    return (
        <div className="grid grid-cols-[minmax(0,1fr)] overflow-hidden rounded-[14px] border border-line bg-surface shadow-[0_1px_3px_rgba(24,18,31,0.04)] lg:h-[max(520px,calc(100svh-210px))] lg:grid-cols-[240px_minmax(0,1fr)] lg:grid-rows-[minmax(0,1fr)]">
            <ConversationList
                conversations={conversations}
                activeId={activeId}
                running={running}
                hrefFor={hrefFor}
                onNew={readOnly ? undefined : startNewConversation}
                onDelete={setConfirmDelete}
            />

            <section
                aria-label="Assistant chat"
                className="@container flex h-[max(460px,calc(100svh-240px))] min-w-0 flex-col lg:h-auto lg:min-h-0"
            >
                {turnedOff && activeId === null ? (
                    <TurnedOffPanel reason={unavailableReason} settingsUrl={settingsUrl} />
                ) : missingCredential && activeId === null ? (
                    <MissingKeyPanel envOverride={envOverride} settingsUrl={settingsUrl} />
                ) : (
                    <>
                        <div className="relative flex min-h-[49px] flex-wrap items-center justify-between gap-x-3 gap-y-2 border-b border-line px-4 py-2.5">
                            <h2 className="min-w-0 flex-1 basis-32 truncate text-[13.5px] font-medium text-foreground">
                                {title}
                            </h2>
                            {!readOnly && (
                                <KeyPicker
                                    label={envOverride ? 'Provider' : 'Key'}
                                    groups={keyGroups}
                                    value={selection}
                                    disabled={running}
                                    onChange={setSelection}
                                />
                            )}
                        </div>

                        {envOverride && !readOnly && (
                            <p className="border-b border-line bg-warning/10 px-4 py-2 text-[12.5px] text-foreground">
                                Assistant uses deployment credentials and ignores saved keys while{' '}
                                <code className="font-mono text-[12px]">CHARTER_AI_KEY_OVERRIDE</code> is enabled.
                            </p>
                        )}

                        <div
                            ref={scrollRef}
                            role="region"
                            aria-label="Messages"
                            tabIndex={0}
                            onScroll={(event) => {
                                const element = event.currentTarget;
                                followRef.current =
                                    element.scrollHeight - element.scrollTop - element.clientHeight < 48;
                            }}
                            className="focus-ring min-h-0 flex-1 overflow-y-auto px-4 py-5 -outline-offset-2"
                        >
                            {messages.length === 0 ? (
                                <div className="flex h-full flex-col items-center justify-center px-2 text-center">
                                    <p className="text-[15px] leading-[22px] font-medium text-foreground">
                                        Ask Assistant about your data
                                    </p>
                                    <p className="mt-1.5 max-w-sm text-[13px] leading-[21px] text-muted">
                                        Assistant can look up the resources, fields, and records you can read.
                                        Conversations are saved to your account.
                                    </p>
                                </div>
                            ) : (
                                <div className="space-y-4">
                                    {messages.map((message, index) => (
                                        <ChatTurn key={`${threadKey}:${index}`} message={message} />
                                    ))}
                                </div>
                            )}
                        </div>

                        <p role="status" className="sr-only">
                            {announcement}
                        </p>

                        {turnedOff ? (
                            <TurnedOffNotice reason={unavailableReason} settingsUrl={settingsUrl} />
                        ) : missingCredential ? (
                            <MissingKeyNotice envOverride={envOverride} settingsUrl={settingsUrl} />
                        ) : (
                            <form
                                className="border-t border-line bg-surface-subtle/60 p-3"
                                onSubmit={(event) => {
                                    event.preventDefault();
                                    void send();
                                }}
                            >
                                {sendError && (
                                    <p
                                        role="alert"
                                        className="mb-2 rounded-[10px] border border-danger/35 bg-danger/10 px-3.5 py-2.5 text-[13px] text-badge-danger [overflow-wrap:anywhere]"
                                    >
                                        {sendError}
                                    </p>
                                )}
                                <label htmlFor="assistant-message" className="sr-only">
                                    Message Assistant
                                </label>
                                <div
                                    className={`flex items-end gap-2 rounded-[12px] border p-2 focus-within:border-accent/60 ${
                                        running ? 'border-line bg-surface-subtle' : 'border-line-strong bg-input-bg'
                                    }`}
                                >
                                    <textarea
                                        ref={composerRef}
                                        id="assistant-message"
                                        rows={2}
                                        maxLength={20000}
                                        value={draft}
                                        aria-describedby="assistant-message-hint"
                                        placeholder={
                                            running
                                                ? 'Assistant is replying…'
                                                : 'Ask about resources, fields, or records…'
                                        }
                                        onChange={(event) => {
                                            historyIndexRef.current = null;
                                            setDraft(event.target.value);
                                        }}
                                        onKeyDown={(event) => {
                                            if (event.nativeEvent.isComposing) {
                                                return;
                                            }
                                            if (event.key === 'Enter' && !event.shiftKey) {
                                                event.preventDefault();
                                                void send();
                                                return;
                                            }
                                            if (
                                                (event.key === 'ArrowUp' || event.key === 'ArrowDown') &&
                                                recallPrompt(event)
                                            ) {
                                                event.preventDefault();
                                            }
                                        }}
                                        className="max-h-40 min-h-11 min-w-0 flex-1 resize-none bg-transparent px-2 py-1.5 text-[14px] leading-[22px] text-foreground outline-none [field-sizing:content] placeholder:text-faint"
                                    />
                                    <button
                                        key={running ? 'stop' : 'send'}
                                        type={running ? 'button' : 'submit'}
                                        onClick={running ? stop : undefined}
                                        disabled={running ? stopping : draft.trim() === ''}
                                        className="focus-ring inline-flex h-9 shrink-0 items-center rounded-[9px] border border-line bg-surface px-3.5 text-[13px] font-medium text-foreground transition-colors hover:border-line-strong hover:bg-surface-subtle disabled:opacity-50"
                                    >
                                        {stopping ? 'Stopping…' : running ? 'Stop' : 'Send'}
                                    </button>
                                </div>
                                <p
                                    id="assistant-message-hint"
                                    className="mt-1.5 px-1 text-[11.5px] leading-4 text-faint"
                                >
                                    {running
                                        ? 'You can send another message when this reply finishes or you stop it.'
                                        : 'Enter sends. Shift+Enter adds a new line.'}
                                </p>
                            </form>
                        )}
                    </>
                )}
            </section>

            {confirmDelete && (
                <DeleteConversationDialog
                    title={confirmDelete.title}
                    deleting={deletingId === confirmDelete.id}
                    onCancel={() => setConfirmDelete(null)}
                    onConfirm={() => deleteConversation(confirmDelete.id)}
                />
            )}
        </div>
    );
}

/** One short sentence per change of activity, so screen readers do not hear every token. */
function liveStatus(message: ChatMessage): string {
    return message.status === 'running' ? `${currentActivity(message)}.` : FINISHED_STATUS[message.status];
}
