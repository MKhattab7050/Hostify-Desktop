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
  const { conversations, conversation, models, settings, chatOp, chatError, openError, refresh, open } = useAi();
  const [input, setInput] = useState('');
  const [query, setQuery] = useState('');
  const [model, setModel] = useState('');
  const [assistants, setAssistants] = useState<Assistant[]>([]);
  const [assistantId, setAssistantId] = useState('');
  const [assistantModel, setAssistantModel] = useState('');
  const [err, setErr] = useState('');
  const [deleting, setDeleting] = useState(false);
  const [menu, setMenu] = useState(false);
  const [panel, setPanel] = useState(false);
  const menuButton = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const messageList = useRef<HTMLDivElement>(null);
  const selected = assistantModel || model || settings?.defaultModel || models?.installed[0]?.name || '';

  useEffect(() => {
    const assistant = assistants.find(item => item.id === assistantId);
    if (!assistant?.publishedVersion) {
      setAssistantModel('');
      return;
    }
    void aiAssistantVersion(assistant.id, assistant.publishedVersion)
      .then(version => setAssistantModel(version.config.model))
      .catch(() => setAssistantModel(''));
  }, [assistantId, assistants]);
  useEffect(() => {
    void aiAssistants()
      .then(items => setAssistants(items.filter(item => item.publishedVersion !== null)))
      .catch(() => setAssistants([]));
  }, []);
  useEffect(() => {
    setAssistantId(conversation?.assistantId ?? '');
  }, [conversation?.id, conversation?.assistantId]);
  useEffect(() => {
    const list = messageList.current;
    if (list) list.scrollTop = list.scrollHeight;
  }, [conversation?.messages]);
  useEffect(() => {
    if (menu) menuRef.current?.querySelector<HTMLButtonElement>('[role=menuitem]')?.focus();
  }, [menu]);

  const closeMenu = () => {
    setMenu(false);
    menuButton.current?.focus();
  };
  const create = async () => {
    try {
      const created = await call<Conversation>('ai_conversation_create', { model: selected });
      await refresh(['conversations']);
      await open(created.id);
      setPanel(false);
    } catch (e) {
      setErr(errorText(e));
    }
  };
  const send = async (regenerateMessageId?: string) => {
    if (!conversation || chatOp || (!regenerateMessageId && !input.trim())) return;
    setErr('');
    try {
      const result = await call<{ opId: string }>('ai_chat_send', {
        conversationId: conversation.id,
        content: input,
        model: selected,
        assistantId: assistantId || undefined,
        ...(regenerateMessageId ? { regenerateMessageId } : {}),
      });
      if (!regenerateMessageId) setInput('');
      useAi.getState().startChat(result.opId);
      await open(conversation.id);
    } catch (e) {
      const code = typeof e === 'object' && e && 'code' in e ? String(e.code) : '';
      setErr(code ? chatErrorMessage(code) : errorText(e));
    }
  };
  const exportFile = async (format: 'md' | 'json') => {
    if (!conversation) return;
    try {
      const file = await call<{ content: string; filename: string }>('ai_conversation_export', {
        id: conversation.id,
        format,
      });
      const link = document.createElement('a');
      link.href = URL.createObjectURL(new Blob([file.content], { type: 'text/plain' }));
      link.download = file.filename;
      link.click();
      URL.revokeObjectURL(link.href);
    } catch (e) {
      setErr(errorText(e));
    }
  };
  const removeConversation = async () => {
    if (!conversation) return;
    await call('ai_conversation_delete', { id: conversation.id });
    useAi.setState({ conversation: undefined });
    await refresh(['conversations']);
  };

  const failure = err || openError || (chatError ? chatErrorMessage(chatError) : '');
  const last = conversation?.messages[conversation.messages.length - 1];
  const status = chatOp
    ? 'Generating…'
    : failure
      ? `Failed: ${failure}`
      : last?.status === 'stopped'
        ? 'Stopped'
        : last?.status === 'failed'
          ? 'Failed: Response failed'
          : '';

  return (
    <div className="ai-chat-page">
      <Head title="Chat" description="Conversations stay in your local AI workspace." />
      <div className="ai-chat-layout">
        <Button
          className="ai-conversations-toggle"
          aria-expanded={panel}
          aria-controls="ai-conversations"
          onClick={() => setPanel(!panel)}
        >
          Conversations
        </Button>
        <ConversationList
          panel={panel}
          create={create}
          query={query}
          setQuery={setQuery}
          conversations={conversations}
          conversation={conversation}
          open={open}
          setPanel={setPanel}
        />
        <Card className="ai-chat-surface p-4">
          <div className="ai-chat-header">
            <strong className="ai-chat-title">{conversation?.title ?? 'New conversation'}</strong>
            <label htmlFor="ai-assistant" className="text-sm">
              Assistant
            </label>
            <select
              id="ai-assistant"
              className="ai-input"
              value={assistantId}
              disabled={!!conversation?.assistantId}
              onChange={event => setAssistantId(event.target.value)}
            >
              <option value="">None</option>
              {assistantId && !assistants.some(assistant => assistant.id === assistantId) && (
                <option value={assistantId}>Assistant unavailable</option>
              )}
              {assistants.map(assistant => (
                <option key={assistant.id} value={assistant.id}>
                  {assistant.name}
                </option>
              ))}
            </select>
            <label htmlFor="ai-model" className="text-sm">
              Model
            </label>
            <select
              id="ai-model"
              className="ai-input"
              disabled={!!assistantId}
              value={selected}
              onChange={event => setModel(event.target.value)}
            >
              <option value="">Choose a model</option>
              {models?.installed.map(installed => (
                <option key={installed.name} value={installed.name}>
                  {installed.name}
                </option>
              ))}
            </select>
            {conversation && (
              <ConversationMenu
                conversation={conversation}
                menuButton={menuButton}
                menu={menu}
                setMenu={setMenu}
                menuRef={menuRef}
                closeMenu={closeMenu}
                open={open}
                refresh={refresh}
                setErr={setErr}
                exportFile={exportFile}
                setDeleting={setDeleting}
              />
            )}
          </div>
          <MessageView messageList={messageList} conversation={conversation} chatOp={chatOp} send={send} />
          {failure && <p className="text-sm text-bad">{failure}</p>}
          <div aria-live="polite" className="sr-only">
            {status}
          </div>
          <Composer
            input={input}
            setInput={setInput}
            selected={selected}
            send={send}
            settings={settings}
            chatOp={chatOp}
            setErr={setErr}
            conversation={conversation}
          />
        </Card>
      </div>
      {deleting && conversation && (
        <Confirm
          title="Delete conversation"
          action="Delete conversation"
          onClose={() => setDeleting(false)}
          onConfirm={removeConversation}
        >
          Delete {conversation.title} and its messages?
        </Confirm>
      )}
    </div>
  );
}
