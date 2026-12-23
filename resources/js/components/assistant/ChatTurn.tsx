import { memo } from 'react';

import { ActivityTrail } from './ActivityTrail';
import { currentActivity } from './describe';
import { Markdown } from './Markdown';
import type { ChatMessage } from './types';

function Cursor() {
    return <span aria-hidden className="inline-block h-3.5 w-1.5 shrink-0 bg-muted motion-safe:animate-pulse" />;
}

function outcomeNote(message: ChatMessage): string | null {
    switch (message.status) {
        case 'stopped':
            return message.content === ''
                ? 'You stopped this run before it answered.'
                : 'You stopped this run. The answer is incomplete.';
        case 'awaiting_approval':
            return 'This run is waiting for approval and cannot continue here.';
        case 'completed':
            return message.content === '' ? 'This run ended without a written answer.' : null;
        default:
            return null;
    }
}

/** One message. Live and stored replies share this path, so both draw the same trail. */
export const ChatTurn = memo(function ChatTurn({ message }: { message: ChatMessage }) {
    if (message.role === 'user') {
        return (
            <div className="flex justify-end">
                <h3 className="sr-only">You asked</h3>
                <div className="max-w-[85%] rounded-[12px] rounded-br-[4px] bg-foreground px-3.5 py-2.5 text-[14px] leading-[23px] whitespace-pre-wrap text-ink [overflow-wrap:anywhere]">
                    {message.content}
                </div>
            </div>
        );
    }

    const running = message.status === 'running';
    const note = outcomeNote(message);

    return (
        <div className="flex w-full min-w-0 flex-col items-start gap-2.5 @lg:w-[92%]">
            <h3 className="text-[11px] leading-[14px] font-medium tracking-[0.04em] text-faint uppercase">Assistant</h3>
            {message.steps.length > 0 && <ActivityTrail message={message} />}
            {message.content !== '' && (
                <div className="w-full min-w-0 rounded-[12px] rounded-bl-[4px] border border-line bg-surface-subtle px-3.5 py-3">
                    <Markdown source={message.content} streaming={running} />
                </div>
            )}
            {running && (
                <p className="flex items-center gap-2 px-0.5 text-[13px] leading-5 text-muted">
                    {currentActivity(message)}…
                    <Cursor />
                </p>
            )}
            {note && <p className="px-0.5 text-[12.5px] leading-5 text-muted">{note}</p>}
            {message.status === 'failed' && (
                <p className="w-full rounded-[10px] border border-danger/35 bg-danger/10 px-3.5 py-2.5 text-[13px] text-badge-danger [overflow-wrap:anywhere]">
                    {message.error || 'This reply did not finish.'}
                </p>
            )}
        </div>
    );
});
