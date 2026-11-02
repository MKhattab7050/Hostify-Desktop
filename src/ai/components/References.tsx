import { Pill } from '../../components/ui';
import type { KnowledgePassage, RetrievalInfo } from '../types';

export function locationText(passage: Pick<KnowledgePassage, 'page' | 'heading' | 'lineStart' | 'lineEnd'>): string {
  const parts: string[] = [];
  if (passage.page != null) parts.push(`Page ${passage.page}`);
  if (passage.heading) parts.push(passage.heading);
  if (passage.lineStart != null) {
    parts.push(passage.lineEnd != null && passage.lineEnd !== passage.lineStart
      ? `Lines ${passage.lineStart}-${passage.lineEnd}`
      : `Line ${passage.lineStart}`);
  }
  return parts.join(' · ');
}

function Passage({ passage }: { passage: KnowledgePassage }) {
  const location = locationText(passage);
  return (
    <details className="rounded-ctl border border-line bg-panel p-2">
      <summary className="cursor-pointer text-sm">
        <span className="font-medium">[{passage.label}]</span>{' '}
        <span dir="auto">{passage.sourceName}</span>
        <span className="text-ink2"> · Revision {passage.revisionNumber}</span>
        {location && <span className="text-ink2" dir="auto"> · {location}</span>}{' '}
        <Pill tone={passage.cited ? 'ok' : 'idle'}>{passage.cited ? 'Cited in answer' : 'Supplied only'}</Pill>
      </summary>
      {passage.deleted
        ? <p className="mt-2 text-sm text-ink2">This source was deleted, so its excerpt was removed.</p>
        : <p className="mt-2 whitespace-pre-wrap text-sm" dir="auto">{passage.excerpt}</p>}
      {passage.stale && !passage.deleted && (
        <p className="mt-2 text-sm text-ink2">The source has been updated since this reply. This is the text the reply used.</p>
      )}
    </details>
  );
}

/** Where a reply's evidence came from. Everything here comes from the server, never from the reply's text. */
export function References({ retrieval, generating }: { retrieval: RetrievalInfo; generating?: boolean }) {
  const { evidence, passages, omittedPassages, unavailableSources, invalidCitations } = retrieval;
  return (
    <div className="mt-3 grid gap-2 rounded-ctl bg-panel2 p-3" aria-label="References">
      <strong className="text-sm">References (keyword search)</strong>
      {evidence === 'none' && (
        <p className="text-sm">No matching passages were found in this assistant's sources, so no reference material was used.</p>
      )}
      {evidence === 'weak' && (
        <p className="text-sm text-warn">Only a few words from the question matched these passages. They may not answer it.</p>
      )}
      {passages.map(passage => <Passage key={passage.label} passage={passage} />)}
      {omittedPassages > 0 && (
        <p className="text-sm text-ink2">
          {omittedPassages} more matching {omittedPassages === 1 ? 'passage' : 'passages'} did not fit in the model's context.
        </p>
      )}
      {unavailableSources.length > 0 && (
        <p className="text-sm text-warn">
          Unavailable sources were skipped: {unavailableSources.map(source => source.name ?? 'Deleted source').join(', ')}.
        </p>
      )}
      {!generating && invalidCitations.length > 0 && (
        <p className="text-sm text-warn">
          The answer mentions {invalidCitations.join(', ')}, which {invalidCitations.length === 1 ? 'does' : 'do'} not match any passage it was given.
        </p>
      )}
      {passages.length > 0 && (
        <p className="text-sm text-ink2">References show what the model was given. They don't prove the answer is correct.</p>
      )}
    </div>
  );
}
