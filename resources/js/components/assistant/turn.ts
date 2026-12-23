import { asRecord, errorMessageFromPayload, redactSecrets } from './stream';
import type { ChatMessage, Step, ToolStep } from './types';

export type StreamPayload = Record<string, unknown> | null;

export const GENERIC_FAILURE = 'Assistant could not complete this reply.';

export function userMessage(id: string, content: string): ChatMessage {
    return { id, role: 'user', content, status: 'completed', durationMs: null, steps: [] };
}

export function runningMessage(id: string): ChatMessage {
    return { id, role: 'assistant', content: '', status: 'running', durationMs: null, steps: [] };
}

function text(value: unknown): string {
    return typeof value === 'string' ? value : '';
}

/** The SDK sends tool output as `{ kind: 'text' | 'json' | 'content', value }`; stored results may already be bare. */
export function unwrapOutput(output: unknown): unknown {
    const record = asRecord(output);
    const wrapped =
        record !== null &&
        'value' in record &&
        Object.keys(record).length === 2 &&
        ['text', 'json', 'content'].includes(text(record.kind));
    const value = wrapped ? record.value : output;

    if (typeof value === 'string' && /^\s*[[{]/.test(value)) {
        try {
            return JSON.parse(value) as unknown;
        } catch {
            return value;
        }
    }
    return value;
}

function outputText(output: unknown): string {
    const value = unwrapOutput(output);
    if (typeof value === 'string') {
        return value;
    }
    return errorMessageFromPayload(asRecord(value), 'The tool call failed.');
}

function closeReasoning(steps: Step[]): Step[] {
    return steps.flatMap((step) => {
        if (step.kind !== 'reasoning' || !step.streaming) {
            return [step];
        }
        return step.text.trim() === '' ? [] : [{ kind: step.kind, id: step.id, text: step.text }];
    });
}

function upsertTool(steps: Step[], id: string, name: string, changes: Partial<ToolStep>): Step[] {
    const index = steps.findIndex((step) => step.kind === 'tool' && step.id === id);
    if (index === -1) {
        const created: ToolStep = {
            kind: 'tool',
            id,
            name: name || 'tool',
            arguments: null,
            state: 'running',
            result: null,
            error: null,
        };
        return [...closeReasoning(steps), { ...created, ...changes }];
    }
    return steps.map((step, position) =>
        position === index && step.kind === 'tool' ? { ...step, name: name || step.name, ...changes } : step,
    );
}

/** Apply one Laravel AI SDK stream event to the running message. Unknown events leave it unchanged. */
export function applyStreamEvent(message: ChatMessage, type: string, payload: StreamPayload): ChatMessage {
    const id = text(payload?.id);
    const { steps } = message;

    switch (type) {
        case 'step_start':
            // Text written before a tool call is interim: the stored answer is the final step's text.
            return { ...message, content: '', steps: closeReasoning(steps) };

        case 'text_delta':
            return { ...message, content: message.content + text(payload?.delta), steps: closeReasoning(steps) };

        case 'reasoning_start':
            return {
                ...message,
                // Providers can reuse a block id in a later step, so the position keeps ids unique.
                steps: [
                    ...closeReasoning(steps),
                    { kind: 'reasoning', id: `${id}:${steps.length}`, text: '', streaming: true },
                ],
            };

        case 'reasoning_delta': {
            const delta = text(payload?.delta);
            const last = steps.at(-1);
            if (last?.kind === 'reasoning' && last.streaming) {
                return { ...message, steps: [...steps.slice(0, -1), { ...last, text: last.text + delta }] };
            }
            return {
                ...message,
                steps: [...steps, { kind: 'reasoning', id: `${id}:${steps.length}`, text: delta, streaming: true }],
            };
        }

        case 'reasoning_end':
            return { ...message, steps: closeReasoning(steps) };

        case 'tool_input_start':
            return { ...message, steps: upsertTool(steps, id, text(payload?.tool_name), {}) };

        case 'tool_input_error':
            return {
                ...message,
                steps: upsertTool(steps, id, text(payload?.tool_name), {
                    arguments: unwrapOutput(payload?.input ?? null),
                    state: 'failed',
                    error: redactSecrets(text(payload?.error)) || 'The tool call was cut off.',
                }),
            };

        case 'tool_call':
            return {
                ...message,
                steps: upsertTool(steps, id, text(payload?.name), { arguments: payload?.arguments ?? null }),
            };

        case 'tool_result': {
            const result = asRecord(payload?.result);
            if (!result) {
                return message;
            }
            const failed = result.failed === true || result.denied === true;
            const changes: Partial<ToolStep> = failed
                ? { state: 'failed', result: null, error: redactSecrets(outputText(result.output)) }
                : {
                      state: payload?.preliminary === true ? 'running' : 'completed',
                      result: unwrapOutput(result.output),
                      error: null,
                  };
            if (result.arguments !== undefined) {
                changes.arguments = result.arguments;
            }
            return { ...message, steps: upsertTool(steps, text(result.id), text(result.name), changes) };
        }

        case 'tool_approval_request':
            return { ...message, status: 'awaiting_approval', steps: closeReasoning(steps) };

        case 'stream_end':
        case 'finished': {
            const finished: ChatMessage = {
                ...message,
                content: text(payload?.text) || text(payload?.output) || message.content,
                steps: closeReasoning(steps),
            };
            if (payload?.finish_reason === 'error') {
                return { ...finished, status: 'failed', error: 'Assistant stopped before finishing the reply.' };
            }
            return finished.status === 'running' ? { ...finished, status: 'completed' } : finished;
        }

        case 'error':
            return {
                ...message,
                status: 'failed',
                error: errorMessageFromPayload(payload, GENERIC_FAILURE),
                steps: closeReasoning(steps),
            };

        default:
            return message;
    }
}

/** Close a run that ended without a final event, keeping every step that arrived. */
export function settle(
    message: ChatMessage,
    status: 'stopped' | 'failed',
    error: string | null,
    durationMs: number,
): ChatMessage {
    const steps = closeReasoning(message.steps);
    if (message.status !== 'running') {
        return { ...message, steps, durationMs };
    }
    return { ...message, steps, status, error, durationMs };
}
