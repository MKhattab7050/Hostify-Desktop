import { useEffect, useState } from 'react';
import { Button, Skeleton } from '../../components/ui';
import { aiKnowledgeSources, errorText } from '../api';
import { useAi } from '../store';
import type { AssistantConfig, KnowledgeSource } from '../types';

const MAX_SOURCES = 20;

/** Source selection for an assistant draft. Only sources with a ready revision can be added. */
export function KnowledgePicker({ draft, change }: { draft: AssistantConfig; change: (patch: Partial<AssistantConfig>) => void }) {
  const go = useAi(state => state.go);
  const [sources, setSources] = useState<KnowledgeSource[]>();
  const [error, setError] = useState('');
  const load = () => {
    setError('');
    aiKnowledgeSources().then(setSources).catch(e => setError(errorText(e)));
  };
  useEffect(load, []);
  const selected = draft.knowledgeSourceIds;
  const missing = sources ? selected.filter(id => !sources.some(source => source.id === id && source.activeRevision)) : [];
  const toggle = (id: string, on: boolean) =>
    change({ knowledgeSourceIds: on ? [...selected, id] : selected.filter(value => value !== id) });

  return (
    <fieldset className="grid gap-2">
      <legend className="text-sm font-semibold">Knowledge sources</legend>
      <p className="text-sm text-ink2">
        Passages are looked up for each question. Sources don't retrain the model. Changes apply to this draft until you
        publish. Published versions keep their selected sources and use the latest ready revision of each one.
      </p>
      {error && (
        <p role="alert" className="text-sm text-bad">
          {error} <Button size="sm" onClick={load}>Retry</Button>
        </p>
      )}
      {!sources && !error && <Skeleton className="h-16" />}
      {sources?.length === 0 && (
        <p className="text-sm">
          No sources yet. <Button size="sm" onClick={() => go('knowledge')}>Add a document</Button>
        </p>
      )}
      {sources?.map(source => {
        const checked = selected.includes(source.id);
        const ready = !!source.activeRevision;
        return (
          <label key={source.id} className={`flex items-center gap-2 text-sm ${ready ? '' : 'text-ink3'}`}>
            <input
              type="checkbox"
              checked={checked}
              disabled={(!ready && !checked) || (!checked && selected.length >= MAX_SOURCES)}
              onChange={event => toggle(source.id, event.target.checked)}
            />
            <span dir="auto">{source.name}</span>
            {!ready && <span className="text-ink3">Not ready: {source.latestRevision.status}</span>}
          </label>
        );
      })}
      {missing.filter(id => !sources?.some(source => source.id === id)).map(id => (
        <label key={id} className="flex items-center gap-2 text-sm text-warn">
          <input type="checkbox" checked onChange={() => toggle(id, false)} />
          Unavailable source. Uncheck it to remove it from this draft.
        </label>
      ))}
      {missing.length > 0 && <p className="text-sm text-warn">Remove unavailable sources before publishing.</p>}
      <label className="mt-2 flex items-start gap-2 text-sm">
        <input
          type="checkbox"
          className="mt-1"
          checked={draft.grounding === 'sources_only'}
          onChange={event => change({ grounding: event.target.checked ? 'sources_only' : 'off' })}
        />
        <span>
          Answer from these sources only
          <span className="block text-ink2">
            If no passage matches, the assistant gives its fallback or handoff message without calling the model. When
            passages do match, the model can still get details wrong, so test it before relying on it.
          </span>
        </span>
      </label>
    </fieldset>
  );
}
