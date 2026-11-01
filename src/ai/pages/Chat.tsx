import { useEffect, useRef, useState } from 'react';
import { Button, Card, Confirm } from '../../components/ui';
import { aiAssistants, aiAssistantVersion, call, chatError as chatErrorMessage, errorText } from '../api';
import { useAi } from '../store';
import type { Assistant, Conversation } from '../types';
import { Head } from '../components/shared';
import { ConversationList } from '../components/ConversationList';
import { ConversationMenu } from '../components/ConversationMenu';
import { MessageView } from '../components/MessageView';
import { Composer } from '../components/Composer';
export function Chat() {
    const { conversations, conversation, models, settings, chatOp, chatError, refresh, open } = useAi();
    const [input, setInput] = useState('');
    const [query, setQuery] = useState('');
    const [model, setModel] = useState('');
    const [assistants, setAssistants] = useState<Assistant[]>([]);
    const [assistantId, setAssistantId] = useState('');
    const [assistantModel, setAssistantModel] = useState('');
    useEffect(() => {
        const assistant = assistants.find(item => item.id === assistantId);
        if (!assistant?.publishedVersion) { setAssistantModel(''); return; }
        void aiAssistantVersion(assistant.id, assistant.publishedVersion).then(config => setAssistantModel(config.model)).catch(() => setAssistantModel(''));
    }, [assistantId, assistants]);
    useEffect(() => { void aiAssistants().then(items => setAssistants(items.filter(item => item.publishedVersion !== null))).catch(() => setAssistants([])); }, []);
    const [err, setErr] = useState('');
    const [deleting, setDeleting] = useState(false);
    const [menu, setMenu] = useState(false);
    const [panel, setPanel] = useState(false);
    const menuButton = useRef<HTMLButtonElement>(null);
    const menuRef = useRef<HTMLDivElement>(null);
    const messageList = useRef<HTMLDivElement>(null);
    const selected = assistantModel || model || settings?.defaultModel || models?.installed[0]?.name || '';
    useEffect(() => { const list = messageList.current; if (list)
        list.scrollTop = list.scrollHeight; }, [conversation?.messages]);
    useEffect(() => { if (menu)
        menuRef.current?.querySelector<HTMLButtonElement>('[role=menuitem]')?.focus(); }, [menu]);
    const closeMenu = () => { setMenu(false); menuButton.current?.focus(); };
    const create = async () => { try {
        const c = await call<Conversation>('ai_conversation_create', { model: selected });
        await refresh(['conversations']);
        await open(c.id);
        setPanel(false);
    }
    catch (e) {
        setErr(errorText(e));
    } };
    const send = async (regenerateMessageId?: string) => { if (!conversation || chatOp || (!regenerateMessageId && !input.trim()))
        return; setErr(''); try {
        const result = await call<{
            opId: string;
        }>('ai_chat_send', { conversationId: conversation.id, content: input, model: selected, assistantId: assistantId || undefined, ...(regenerateMessageId ? { regenerateMessageId } : {}) });
        setInput('');
        await open(conversation.id);
        useAi.setState({ chatOp: result.opId, chatError: undefined });
    }
    catch (e) {
        const code = typeof e === 'object' && e && 'code' in e ? String(e.code) : '';
        setErr(code ? chatErrorMessage(code) : errorText(e));
    } };
    const exportFile = async (format: 'md' | 'json') => { if (!conversation)
        return; try {
        const file = await call<{
            content: string;
            filename: string;
        }>('ai_conversation_export', { id: conversation.id, format });
        const a = document.createElement('a');
        a.href = URL.createObjectURL(new Blob([file.content], { type: 'text/plain' }));
        a.download = file.filename;
        a.click();
        URL.revokeObjectURL(a.href);
    }
    catch (e) {
        setErr(errorText(e));
    } };
    const last = conversation?.messages[conversation.messages.length - 1];
    const status = chatOp ? 'Generatingâ€¦' : err || chatError ? `Failed: ${err || chatErrorMessage(chatError!)}` : last?.status === 'stopped' ? 'Stopped' : last?.status === 'failed' ? 'Failed: Response failed' : '';
    return <div className="ai-chat-page"><Head title="Chat" description="Conversations stay in your local AI workspace."/><div className="ai-chat-layout">
 <Button className="ai-conversations-toggle" aria-expanded={panel} aria-controls="ai-conversations" onClick={() => setPanel(!panel)}>Conversations</Button>
 <ConversationList panel={panel} create={create} query={query} setQuery={setQuery} conversations={conversations} conversation={conversation} open={open} setPanel={setPanel} />
 <Card className="ai-chat-surface p-4"><div className="ai-chat-header"><strong className="ai-chat-title">{conversation?.title ?? 'New conversation'}</strong><label htmlFor="ai-assistant" className="text-sm">Assistant</label><select id="ai-assistant" className="ai-input" value={assistantId} onChange={e => setAssistantId(e.target.value)}><option value="">None</option>{assistants.map(a => <option key={a.id} value={a.id}>{a.name}</option>)}</select><label htmlFor="ai-model" className="text-sm">Model</label><select id="ai-model" className="ai-input" disabled={!!assistantId} value={selected} onChange={e => setModel(e.target.value)}><option value="">Choose a model</option>{models?.installed.map(m => <option key={m.name} value={m.name}>{m.name}</option>)}</select>{conversation && <ConversationMenu conversation={conversation} menuButton={menuButton} menu={menu} setMenu={setMenu} menuRef={menuRef} closeMenu={closeMenu} open={open} refresh={refresh} setErr={setErr} exportFile={exportFile} setDeleting={setDeleting} />}</div>
 <MessageView messageList={messageList} conversation={conversation} chatOp={chatOp} send={send} />
 {(err || chatError) && <p className="text-sm text-bad">{err || chatErrorMessage(chatError!)}</p>}<div aria-live="polite" className="sr-only">{status}</div><Composer input={input} setInput={setInput} selected={selected} send={send} settings={settings} chatOp={chatOp} setErr={setErr} conversation={conversation} /></Card></div>
 {deleting && conversation && <Confirm title="Delete conversation" action="Delete conversation" onClose={() => setDeleting(false)} onConfirm={async () => { await call('ai_conversation_delete', { id: conversation.id }); useAi.setState({ conversation: undefined }); await refresh(['conversations']); }}>Delete {conversation.title} and its messages?</Confirm>}</div>;
}


