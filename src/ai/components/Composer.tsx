import { Button } from '../../components/ui';
import { call, errorText } from '../api';
import { useAi } from '../store';
import { primary } from './shared';

type Props = {
  input: string;
  setInput: (value: string) => void;
  selected: string;
  send: (id?: string) => Promise<void>;
  settings: ReturnType<typeof useAi.getState>['settings'];
  chatOp: string | undefined;
  setErr: (value: string) => void;
  conversation: ReturnType<typeof useAi.getState>['conversation'];
};

export function Composer({ input, setInput, selected, send, settings, chatOp, setErr, conversation }: Props) {
  return (
    <div className="ai-composer-area">
      <label
        htmlFor="ai-composer"
        className="text-sm font-semibold"
      >
        Message
      </label>
      <textarea
        id="ai-composer"
        dir="auto"
        className="ai-input ai-composer mt-1 w-full"
        value={input}
        onChange={e => setInput(e.target.value)}
        onKeyDown={e => {
          if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            if (selected)
              void send();
          }
        }}
        maxLength={settings?.maxInputChars ?? 32000}
        placeholder="Write a message"
      />
      <div className="mt-2 flex items-center justify-between text-sm text-ink2">
        <span>{input.length.toLocaleString()} / {(settings?.maxInputChars ?? 32000).toLocaleString()}</span>
        {chatOp ? (
          <Button onClick={() => void call('ai_chat_stop', { opId: chatOp }).catch(e => setErr(errorText(e)))}>
            Stop
          </Button>
        ) : (
          <Button
            className={primary}
            disabled={!conversation || !selected || !input.trim()}
            onClick={() => void send()}
          >
            Send
          </Button>
        )}
      </div>
    </div>
  );
}
