import { useCallback, useEffect, useRef, useState } from 'react';
import { Button, Card, Confirm, Freshness, LoadError, Modal, Notice, Pill, Skeleton } from '../../components/ui';
import {
  aiKnowledgeDelete,
  aiKnowledgeImport,
  aiKnowledgePreview,
  aiKnowledgeReindex,
  aiKnowledgeReplace,
  aiKnowledgeSearch,
  aiKnowledgeSources,
  aiOpCancel,
  errorText,
  onAiKnowledge,
  pickKnowledgeFile,
} from '../api';
import { errorCode, requestErrorText } from '../errors';
import { Head, primary } from '../components/shared';
import { References, locationText } from '../components/References';
import type { KnowledgeChunk, KnowledgeEvent, KnowledgeRevision, KnowledgeSource, RetrievalInfo } from '../types';

const BUSY: KnowledgeRevision['status'][] = ['queued', 'extracting', 'indexing'];
const isBusy = (source: KnowledgeSource) => BUSY.includes(source.latestRevision.status);

/** Named phases, with counts only when the engine measured them. */
export function phaseText(status: string, event?: KnowledgeEvent): string {
  if (event?.phase === 'extracting' && event.pagesTotal) return `Reading text: page ${event.pagesDone ?? 0} of ${event.pagesTotal}`;
  if (event?.phase === 'indexing' && event.chunksTotal) return `Indexing: ${event.chunksDone ?? 0} of ${event.chunksTotal} passages`;
  const phase = event?.phase ?? status;
  return ({ queued: 'Waiting to start', extracting: 'Reading text', chunking: 'Splitting into passages', indexing: 'Indexing' } as Record<string, string>)[phase] ?? 'Working';
}

function statusPill(source: KnowledgeSource) {
  const status = source.latestRevision.status;
  if (isBusy(source)) return <Pill tone="wait" busy>{source.activeRevision ? 'Updating' : 'Importing'}</Pill>;
  if (status === 'ready') return <Pill tone="ok">Ready</Pill>;
  const label = status === 'failed' ? 'Failed' : status === 'cancelled' ? 'Cancelled' : 'Interrupted';
  return <Pill tone={status === 'failed' ? 'bad' : 'idle'}>{source.activeRevision ? `Ready · update ${label.toLowerCase()}` : label}</Pill>;
}

function usageText(source: KnowledgeSource) {
  if (source.usedBy.length === 0) return 'Not used by an assistant';
  return `Used by ${source.usedBy.map(use => use.assistantName).join(', ')}`;
}

export function Knowledge() {
  const [sources, setSources] = useState<KnowledgeSource[]>();
  const [loadedAt, setLoadedAt] = useState<number>();
  const [loadError, setLoadError] = useState('');
  const [actionError, setActionError] = useState('');
  const [query, setQuery] = useState('');
  const [progress, setProgress] = useState<Record<string, KnowledgeEvent>>({});
  const [duplicate, setDuplicate] = useState<{ path: string; message: string }>();
  const [deleting, setDeleting] = useState<KnowledgeSource>();
  const [previewing, setPreviewing] = useState<KnowledgeSource>();
  const [notice, setNotice] = useState('');
  const queryRef = useRef(query);
  queryRef.current = query;

  const load = useCallback(async () => {
    try {
      setSources(await aiKnowledgeSources(queryRef.current || undefined));
      setLoadedAt(Date.now());
      setLoadError('');
    } catch (e) {
      setLoadError(requestErrorText(e));
    }
  }, []);
  useEffect(() => {
    const timer = setTimeout(() => void load(), 150);
    return () => clearTimeout(timer);
  }, [load, query]);
  useEffect(() => {
    const off = onAiKnowledge(event => {
      setProgress(current => ({ ...current, [event.sourceId]: event }));
      void load();
    });
    return () => void off.then(unsubscribe => unsubscribe());
  }, [load]);

  const run = async (task: () => Promise<unknown>) => {
    setActionError('');
    setNotice('');
    try {
      await task();
      await load();
    } catch (e) {
      setActionError(requestErrorText(e));
    }
  };
  const importFile = async (path: string, keepBoth = false) => {
    setDuplicate(undefined);
    setActionError('');
    setNotice('');
    try {
      await aiKnowledgeImport(path, keepBoth ? 'keep_both' : 'reject');
      await load();
    } catch (e) {
      if (errorCode(e) === 'duplicate') setDuplicate({ path, message: errorText(e) });
      else setActionError(requestErrorText(e));
    }
  };
  const pickAndImport = async () => {
    try {
      const path = await pickKnowledgeFile();
      if (path) await importFile(path);
    } catch (e) {
      setActionError(requestErrorText(e));
    }
  };
  const replace = (source: KnowledgeSource) =>
    run(async () => {
      const path = await pickKnowledgeFile();
      if (!path) return;
      const result = await aiKnowledgeReplace(source.id, path);
      if ('unchanged' in result) setNotice(`${source.name} is unchanged. That file has the same content.`);
    });

  return (
    <>
      <Head title="Knowledge" description="Documents your assistants can look up. They stay on this computer." />
      <Notice className="mb-4" title="How knowledge works">
        Documents don't retrain the model. For each question, Hostify finds matching passages by keyword and gives them to
        the model, which can still get things wrong. Supports .txt, .md and text-based .pdf. Scanned PDFs need OCR, which
        isn't supported. Semantic search isn't available in this version.
      </Notice>
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <Button className={primary} onClick={() => void pickAndImport()}>Add document</Button>
        <input
          aria-label="Search sources"
          placeholder="Search sources"
          dir="auto"
          className="min-w-[200px] flex-1 rounded-ctl border border-line bg-panel px-3 py-2 text-ink"
          value={query}
          onChange={event => setQuery(event.target.value)}
        />
        {sources && <Freshness at={loadedAt} error={loadError || undefined} onRetry={() => void load()} />}
      </div>
      {actionError && <Notice tone="bad" className="mb-4">{actionError}</Notice>}
      {notice && <Notice className="mb-4">{notice}</Notice>}
      {duplicate && (
        <Notice
          tone="warn"
          className="mb-4"
          title="Already imported"
          action={<Button size="sm" onClick={() => void importFile(duplicate.path, true)}>Import anyway</Button>}
        >
          {duplicate.message}
        </Notice>
      )}
      {!sources && loadError && <Card><LoadError what="knowledge sources" error={loadError} onRetry={() => void load()} /></Card>}
      {!sources && !loadError && <Skeleton className="h-32" />}
      {sources?.length === 0 && (
        <Card className="p-6 text-center text-ink2">
          {query ? 'No sources match your search.' : 'No documents yet. Add one to use it with an assistant.'}
        </Card>
      )}
      <div className="grid gap-3">
        {sources?.map(source => (
          <SourceRow
            key={source.id}
            source={source}
            event={progress[source.id]}
            onCancel={opId => void run(() => aiOpCancel(opId))}
            onPreview={() => setPreviewing(source)}
            onReplace={() => void replace(source)}
            onReindex={() => void run(() => aiKnowledgeReindex(source.id))}
            onDelete={() => setDeleting(source)}
          />
        ))}
      </div>
      {sources && sources.length > 0 && <TrySearch />}
      {previewing && <Preview source={previewing} onClose={() => setPreviewing(undefined)} />}
      {deleting && (
        <Confirm
          title="Delete source"
          action="Delete source"
          typeName={deleting.name}
          onClose={() => setDeleting(undefined)}
          onConfirm={async () => {
            const result = await aiKnowledgeDelete(deleting.id, deleting.name);
            setNotice(result.draftsUpdated
              ? `Deleted. Removed from ${result.draftsUpdated} assistant ${result.draftsUpdated === 1 ? 'draft' : 'drafts'}. Republish to apply that.`
              : 'Deleted.');
            await load();
          }}
        >
          <p dir="auto">This removes the stored copy, extracted text and search index for {deleting.name}.</p>
          {deleting.usedBy.length > 0 && (
            <ul className="mt-2 list-disc ps-5">
              {deleting.usedBy.map(use => (
                <li key={use.assistantId} dir="auto">
                  {use.assistantName}: {use.inDraft ? 'removed from the draft. ' : ''}
                  {use.publishedVersions.length > 0 && `Published ${use.publishedVersions.length === 1 ? 'version' : 'versions'} ${use.publishedVersions.join(', ')} will report this source as unavailable.`}
                </li>
              ))}
            </ul>
          )}
          <p className="mt-2">
            Saved conversations keep their replies, which may contain information from this document. Their reference
            excerpts are removed.
          </p>
        </Confirm>
      )}
    </>
  );
}

function SourceRow({ source, event, onCancel, onPreview, onReplace, onReindex, onDelete }: {
  source: KnowledgeSource;
  event?: KnowledgeEvent;
  onCancel: (opId: string) => void;
  onPreview: () => void;
  onReplace: () => void;
  onReindex: () => void;
  onDelete: () => void;
}) {
  const busy = isBusy(source);
  const latest = source.latestRevision;
  const active = source.activeRevision;
  const opId = latest.opId ?? event?.opId;
  const failed = latest.error && latest.status !== 'ready';
  return (
    <Card className="grid gap-2 p-4">
      <div className="flex flex-wrap items-center gap-2">
        <strong className="min-w-0 break-words" dir="auto">{source.name}</strong>
        <span className="text-sm uppercase text-ink3">{source.kind}</span>
        {statusPill(source)}
      </div>
      <p className="text-sm text-ink2">
        {active ? `Revision ${active.number}` : 'No usable revision'}
        {active?.pageCount != null && ` · ${active.pageCount} ${active.pageCount === 1 ? 'page' : 'pages'}`}
        {active?.chunkCount != null && ` · ${active.chunkCount} ${active.chunkCount === 1 ? 'passage' : 'passages'}`}
        {` · Updated ${new Date(source.updatedAt).toLocaleString()}`}
        {` · ${usageText(source)}`}
      </p>
      {busy && (
        <p role="status" className="text-sm">
          {phaseText(latest.status, event)}
          {active && ` Revision ${active.number} stays in use until this finishes.`}
        </p>
      )}
      {failed && (
        <p role="alert" className="text-sm text-bad">
          {latest.error!.message}
          {active && ` Revision ${active.number} is still in use.`}
        </p>
      )}
      {latest.status === 'interrupted' && !failed && (
        <p className="text-sm text-warn">Hostify stopped before this finished. Try again.</p>
      )}
      <div className="flex flex-wrap gap-2">
        {busy && opId && <Button size="sm" onClick={() => onCancel(opId)}>Cancel</Button>}
        {active && <Button size="sm" onClick={onPreview}>Preview</Button>}
        {!busy && <Button size="sm" onClick={onReplace}>Update file</Button>}
        {!busy && <Button size="sm" onClick={onReindex}>{active ? 'Reindex' : 'Try again'}</Button>}
        <Button size="sm" variant="danger" onClick={onDelete}>Delete</Button>
      </div>
    </Card>
  );
}

function Preview({ source, onClose }: { source: KnowledgeSource; onClose: () => void }) {
  const [chunks, setChunks] = useState<KnowledgeChunk[]>([]);
  const [total, setTotal] = useState<number>();
  const [error, setError] = useState('');
  const more = useCallback((offset: number) => {
    setError('');
    aiKnowledgePreview(source.id, offset)
      .then(page => {
        setChunks(current => (offset === 0 ? page.chunks : [...current, ...page.chunks]));
        setTotal(page.total);
      })
      .catch(e => setError(requestErrorText(e)));
  }, [source.id]);
  useEffect(() => more(0), [more]);
  return (
    <Modal wide title={`Extracted text: ${source.name}`} onClose={onClose}>
      <p className="mb-3 text-sm text-ink2">This is the text Hostify extracted and searches. Check it matches the document.</p>
      {error && <p role="alert" className="mb-2 text-sm text-bad">{error}</p>}
      {total === undefined && !error && <Skeleton className="h-24" />}
      <div className="grid max-h-[50vh] gap-3 overflow-y-auto">
        {chunks.map(chunk => (
          <div key={chunk.ordinal} className="rounded-ctl border border-line p-2">
            {locationText(chunk) && <p className="text-xs text-ink3" dir="auto">{locationText(chunk)}</p>}
            <p className="whitespace-pre-wrap text-sm" dir="auto">{chunk.text}</p>
          </div>
        ))}
      </div>
      {total !== undefined && chunks.length < total && (
        <Button className="mt-3" size="sm" onClick={() => more(chunks.length)}>Show more ({chunks.length} of {total})</Button>
      )}
    </Modal>
  );
}

function TrySearch() {
  const [query, setQuery] = useState('');
  const [result, setResult] = useState<RetrievalInfo>();
  const [error, setError] = useState('');
  const search = async () => {
    if (!query.trim()) return;
    setError('');
    try {
      const found = await aiKnowledgeSearch(query);
      setResult({ ...found, omittedPassages: 0, unavailableSources: [], invalidCitations: [] });
    } catch (e) {
      setError(requestErrorText(e));
    }
  };
  return (
    <section className="mt-6" aria-label="Try a search">
      <h2 className="mb-1 font-semibold">Try a search</h2>
      <p className="mb-2 text-sm text-ink2">See which passages a question finds. This doesn't use a model.</p>
      <form className="flex gap-2" onSubmit={event => { event.preventDefault(); void search(); }}>
        <input
          aria-label="Search question"
          dir="auto"
          className="min-w-0 flex-1 rounded-ctl border border-line bg-panel px-3 py-2 text-ink"
          value={query}
          onChange={event => setQuery(event.target.value)}
        />
        <Button type="submit">Search</Button>
      </form>
      {error && <p role="alert" className="mt-2 text-sm text-bad">{error}</p>}
      {result && <References retrieval={result} />}
    </section>
  );
}
