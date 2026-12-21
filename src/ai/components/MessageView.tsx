import type { RefObject } from 'react';
import { Copy, RefreshCw } from 'lucide-react';
import { SafeMarkdown } from '../markdown';
import { useAi } from '../store';
import { References } from './References';

type Props = {
  messageList: RefObject<HTMLDivElement | null>;
  conversation: ReturnType<typeof useAi.getState>['conversation'];
  chatOp: string | undefined;
  send: (id?: string) => Promise<void>;
};

export function MessageView({ messageList, conversation, chatOp, send }: Props) {
  return (
    <>
      <div
        ref={messageList}
        className="ai-message-list"
      >
        {!conversation && (
          <p className="text-ink2">Create a conversation to begin. Only installed models can be selected.</p>
        )}
        {conversation?.messages.map(m => (
          <div
            key={m.id}
            className={`ai-message ${m.role === 'user' ? 'ai-message-user' : ''}`}
            dir="auto"
          >
            <div className="ai-message-heading">
              <strong>{m.role === 'user' ? 'You' : 'Assistant'}</strong>
              {m.status !== 'complete' && <span className="text-ink2">{m.status}</span>}
              <div className="ai-message-actions">
                <button
                  className="ai-icon-button"
                  aria-label="Copy message"
                  title="Copy message"
                  onClick={() => void navigator.clipboard.writeText(m.content)}
                >
                  <Copy size={15}/>
                </button>
                {m.role === 'assistant' && m.id === conversation.messages[conversation.messages.length - 1]?.id &&
                  !chatOp && (
                    <button
                      className="ai-icon-button"
                      aria-label="Regenerate response"
                      title="Regenerate response"
                      onClick={() => void send(m.id)}
                    >
                      <RefreshCw size={15}/>
                    </button>
                  )}
              </div>
            </div>
            <div dir="auto">
              <SafeMarkdown text={m.content}/>
            </div>
            {m.retrieval && (
              <References
                retrieval={m.retrieval}
                generating={!!chatOp && m.id === conversation.messages[conversation.messages.length - 1]?.id}
              />
            )}
          </div>
        ))}
      </div>
      {chatOp && <p className="ai-streaming">Generating…</p>}
    </>
  );
}
