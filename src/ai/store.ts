import { create } from 'zustand';
import { call, onAiChat, onAiConversationChanged, onAiOp } from './api';
import { errorText, requestErrorText } from './errors';
import type { Settings, Status, Hardware, CatalogModel, Models, Conversation, ConversationSummary, Op } from './types';
export type Page = 'overview' | 'chat' | 'models' | 'assistants' | 'knowledge' | 'api' | 'remote' | 'activity' | 'settings';
type Resource = 'settings' | 'status' | 'hardware' | 'catalog' | 'models' | 'conversations';
type Meta = {
    at?: number;
    error?: string;
    loading?: boolean;
};
type State = {
    workspace: 'hosting' | 'ai';
    page: Page;
    settings?: Settings;
    status?: Status;
    hardware?: Hardware;
    catalog?: CatalogModel[];
    models?: Models;
    conversations?: ConversationSummary[];
    conversation?: Conversation;
    meta: Record<string, Meta>;
    ops: Record<string, Op>;
    chatOp?: string;
    doneChatOps: string[];
    startChat: (opId: string) => void;
    /** Code from a failed reply. Pass it through chatError() to display it. */
    chatError?: string;
    /** Display text for a conversation that could not be opened. */
    openError?: string;
    booted: boolean;
    setWorkspace: (workspace: 'hosting' | 'ai') => void;
    go: (page: Page) => void;
    refresh: (keys?: Resource[]) => Promise<void>;
    open: (id: string) => Promise<void>;
    boot: () => Promise<void>;
};
const commands: Record<Resource, string> = {
    settings: 'ai_settings_get',
    status: 'ai_status',
    hardware: 'ai_hardware',
    catalog: 'ai_catalog',
    models: 'ai_models',
    conversations: 'ai_conversations',
};
export const useAi = create<State>((set, get) => ({
    workspace: 'hosting',
    page: 'overview',
    meta: {},
    ops: {},
    booted: false,
    doneChatOps: [],
    startChat: (opId) => set((state) => ({ chatOp: state.doneChatOps.includes(opId) ? undefined : opId, chatError: undefined })),
    setWorkspace: (workspace) => {
        set({ workspace });
        if (workspace === 'ai')
            void get().boot();
    },
    go: (page) => set({ page }),
    refresh: async (keys = ['settings', 'status', 'hardware', 'catalog', 'models', 'conversations']) => {
        await Promise.all(keys.map(async (key) => {
            set((state) => ({ meta: { ...state.meta, [key]: { ...state.meta[key], loading: true } } }));
            try {
                const data = await call(commands[key]);
                set((state) => ({ [key]: data, meta: { ...state.meta, [key]: { at: Date.now() } } }));
            }
            catch (error) {
                set((state) => ({
                    meta: { ...state.meta, [key]: { ...state.meta[key], loading: false, error: errorText(error) } },
                }));
            }
        }));
    },
    open: async (id) => {
        try {
            const conversation = await call<Conversation>('ai_conversation', { id });
            set({ conversation, openError: undefined });
        }
        catch (error) {
            set({ openError: requestErrorText(error) });
        }
    },
    boot: async () => {
        if (get().booted)
            return;
        set({ booted: true });
        await onAiConversationChanged(({ conversationId }) => {
            void get().refresh(['conversations']);
            if (get().conversation?.id === conversationId)
                void get().open(conversationId);
        });
        await onAiOp((op) => {
            set((state) => ({ ops: { ...state.ops, [op.opId]: op } }));
            if (op.state === 'done')
                void get().refresh(['models', 'catalog']);
        });
        await onAiChat((event) => {
            if (!event.conversationId) return;
            set((state) => {
                let conversation = state.conversation;
                if (conversation && event.conversationId && conversation.id === event.conversationId) {
                    conversation = {
                        ...conversation,
                        messages: conversation.messages.map((message) => message.id === event.messageId
                            ? { ...message, content: message.content + (event.delta ?? ''), status: event.status ?? message.status, usage: event.usage ?? message.usage, retrieval: event.retrieval ?? message.retrieval }
                            : message),
                    };
                }
                return {
                    conversation,
                    doneChatOps: event.done ? [...state.doneChatOps.filter(id => id !== event.opId), event.opId].slice(-20) : state.doneChatOps,
                    chatOp: event.done && state.chatOp === event.opId ? undefined : state.chatOp,
                    chatError: event.error?.code ?? state.chatError,
                };
            });
            if (event.done) {
                if (get().conversation?.id === event.conversationId) void get().open(event.conversationId);
                void get().refresh(['conversations']);
            }
        });
        await get().refresh();
    },
}));

