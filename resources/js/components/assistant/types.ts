export interface AssistantProvider {
    name: string;
    label: string;
}

export interface AssistantKey {
    id: string;
    name: string;
    provider: string;
    keyPrefix: string | null;
    scope: 'user' | 'system';
    enabled: boolean;
    isDefault: boolean;
    available: boolean;
    /** `disabled` comes from the deployment; `unsupported` providers can't chat at all. */
    providerStatus: 'offered' | 'disabled' | 'unsupported';
    createdAt: string;
}

export interface AssistantConversationSummary {
    id: string;
    title: string;
    updatedAt: string;
    keyId: string | null;
    /** Where the last run's key came from. */
    keySource: 'user' | 'system' | 'environment' | null;
    provider: string | null;
}

export interface ReasoningStep {
    kind: 'reasoning';
    id: string;
    text: string;
    /** Set only while a live run is still writing this block. */
    streaming?: boolean;
}

export interface ToolStep {
    kind: 'tool';
    id: string;
    name: string;
    arguments: unknown;
    state: 'running' | 'completed' | 'stopped' | 'failed';
    result: unknown;
    error: string | null;
}

export type Step = ReasoningStep | ToolStep;

export interface AssistantMessage {
    id: string;
    role: 'user' | 'assistant';
    content: string;
    status: 'completed' | 'awaiting_approval' | 'stopped' | 'failed';
    durationMs: number | null;
    steps: Step[];
}

/** A stored message, or the live one, which can also be running. */
export interface ChatMessage extends Omit<AssistantMessage, 'status'> {
    status: AssistantMessage['status'] | 'running';
    error?: string | null;
}

export interface AssistantConversation {
    id: string;
    title: string;
    messages: AssistantMessage[];
}

export interface AssistantChatProps {
    available: boolean;
    /** Assistant is on, but this user has no provider key it could use. */
    missingCredential: boolean;
    unavailableReason: string | null;
    envOverride: boolean;
    providers: AssistantProvider[];
    keys: AssistantKey[];
    conversations: AssistantConversationSummary[];
    conversation: AssistantConversation | null;
    selectedConversationId: string | null;
    streamUrl: string;
    conversationDeleteUrl: string;
    settingsUrl: string;
    isOperator: boolean;
}

export interface AssistantSettingsProps {
    enabled: boolean;
    envDisabled: boolean;
    envOverride: boolean;
    disabledProviders: string[];
    providers: AssistantProvider[];
    systemKeys: AssistantKey[];
    personalKeys: AssistantKey[];
    addPersonalKey: boolean;
}
