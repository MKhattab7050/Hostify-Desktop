import { Button, Card } from '../../components/ui';
import { useAi } from '../store';
import { Resource, primary } from './shared';

type Props = {
  panel: boolean;
  create: () => Promise<void>;
  query: string;
  setQuery: (value: string) => void;
  conversations: ReturnType<typeof useAi.getState>['conversations'];
  conversation: ReturnType<typeof useAi.getState>['conversation'];
  open: ReturnType<typeof useAi.getState>['open'];
  setPanel: (value: boolean) => void;
};

export function ConversationList({
  panel, create, query, setQuery, conversations, conversation, open, setPanel,
}: Props) {
  return (
    <Card
      id="ai-conversations"
      className={`ai-conversations p-3 ${panel ? 'is-open' : ''}`}
    >
      <Button
        className={`${primary} w-full`}
        onClick={() => void create()}
      >
        New conversation
      </Button>
      <label
        className="sr-only"
        htmlFor="ai-search"
      >
        Search conversations
      </label>
      <input
        id="ai-search"
        className="ai-input mt-3 w-full"
        placeholder="Search conversations"
        value={query}
        onChange={e => setQuery(e.target.value)}
      />
      <Resource name="conversations">
        <div className="mt-2 grid gap-1">
          {conversations?.filter(c => c.title.toLowerCase().includes(query.toLowerCase())).map(c => (
            <button
              key={c.id}
              className={`rounded-ctl p-2 text-start hover:bg-panel2 ${
                conversation?.id === c.id ? 'bg-panel2 font-semibold' : ''
              }`}
              onClick={() => {
                void open(c.id);
                setPanel(false);
              }}
            >
              {c.title}
            </button>
          ))}
          {!conversations?.length && <p className="p-2 text-sm text-ink2">No conversations yet.</p>}
        </div>
      </Resource>
    </Card>
  );
}
