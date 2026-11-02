// Preview-only sample data. Nothing here reads a file or searches a real index.
import type { KnowledgeChunk, KnowledgeEvent, KnowledgePassage, KnowledgeRevision, KnowledgeSource, RetrievalInfo } from './types';

type Stored = KnowledgeSource & { chunks: KnowledgeChunk[]; revisions: KnowledgeRevision[] };
const now = () => new Date().toISOString();
const revision = (number: number, status: KnowledgeRevision['status'], chunkCount?: number): KnowledgeRevision => ({
  id: crypto.randomUUID(), number, status, contentHash: crypto.randomUUID(), byteSize: 2048, createdAt: now(),
  ...(status === 'ready' ? { readyAt: now(), chunkCount, charCount: 900, retrievalBackend: 'lexical_fts5' as const, indexVersion: 1 } : {}),
});
const sample = (name: string, kind: KnowledgeSource['kind'], chunks: KnowledgeChunk[]): Stored => {
  const active = revision(1, 'ready', chunks.length);
  return { id: crypto.randomUUID(), name, kind, createdAt: now(), updatedAt: now(), activeRevision: active, latestRevision: active, usedBy: [], chunks, revisions: [active] };
};
let sources: Stored[] = [
  sample('سياسة الاسترجاع.md', 'md', [
    { ordinal: 0, heading: 'الاسترجاع', lineStart: 1, lineEnd: 4, text: 'يمكن استرجاع المنتجات خلال 14 يوماً من تاريخ الاستلام بشرط وجود الفاتورة.' },
  ]),
  sample('Shipping guide.pdf', 'pdf', [
    { ordinal: 0, page: 2, text: 'Standard shipping inside Cairo takes 2 to 3 working days.' },
  ]),
];
const pending = new Map<string, () => void>();
const fail = (code: string, message: string) => ({ code, message });
const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;
const kindOf = (name: string): KnowledgeSource['kind'] | undefined => {
  const extension = name.split('.').pop()?.toLowerCase();
  return extension === 'txt' || extension === 'md' || extension === 'pdf' ? extension : undefined;
};
const find = (id: string) => {
  const source = sources.find(item => item.id === id);
  if (!source) throw fail('not_found', 'Source not found.');
  return source;
};

/** Plays realistic phases. A path containing "scanned", "locked" or "slow" picks a failure or a long run. */
function ingest(source: Stored, path: string, emit: (event: string, data: unknown) => void) {
  const opId = crypto.randomUUID();
  const next = revision((source.latestRevision?.number ?? 0) + 1, 'queued');
  next.opId = opId;
  source.latestRevision = next;
  source.revisions.unshift(next);
  const send = (phase: KnowledgeEvent['phase'], extra: Partial<KnowledgeEvent> = {}) =>
    emit('ai_knowledge', { opId, sourceId: source.id, revisionId: next.id, phase, ...extra });
  const timers: ReturnType<typeof setTimeout>[] = [];
  const at = (ms: number, step: () => void) => timers.push(setTimeout(step, ms));
  const pace = /slow/i.test(path) ? 1500 : 150;
  pending.set(opId, () => {
    timers.forEach(clearTimeout);
    pending.delete(opId);
    next.status = 'cancelled';
    send('cancelled');
  });
  at(pace, () => { next.status = 'extracting'; send('extracting'); });
  if (/scanned|locked/i.test(path)) {
    const error = /locked/i.test(path)
      ? fail('encrypted_pdf', 'This PDF is encrypted.')
      : fail('no_text', 'No usable text was found. Scanned PDFs need OCR, which is not supported.');
    at(pace * 2, () => { pending.delete(opId); next.status = 'failed'; next.error = error; send('failed', { error }); });
  } else {
    at(pace * 2, () => { next.status = 'indexing'; send('indexing', { chunksDone: 0, chunksTotal: 2 }); });
    at(pace * 3, () => {
      pending.delete(opId);
      next.status = 'ready';
      next.readyAt = now();
      next.chunkCount = 1;
      next.charCount = 80;
      next.retrievalBackend = 'lexical_fts5';
      next.indexVersion = 1;
      if (source.activeRevision) source.activeRevision.status = 'superseded';
      source.activeRevision = next;
      source.updatedAt = now();
      source.chunks = [{ ordinal: 0, lineStart: 1, lineEnd: 2, text: `Refunds are accepted within 14 days. Revision ${next.number} of ${source.name}.` }];
      send('ready');
    });
  }
  return { opId, sourceId: source.id, revisionId: next.id };
}

/** The preview's stand-in for retrieval: a word match, labelled as such by the sample badge in the UI. */
export function mockRetrieve(ids: string[], query: string): RetrievalInfo {
  const words = query.toLowerCase().split(/\s+/).filter(word => word.length > 2);
  const passages: KnowledgePassage[] = [];
  const available = sources.filter(source => ids.includes(source.id) && source.activeRevision);
  for (const source of available) {
    for (const chunk of source.chunks) {
      if (!words.some(word => chunk.text.toLowerCase().includes(word))) continue;
      passages.push({
        label: `S${passages.length + 1}`, sourceId: source.id, sourceName: source.name,
        revisionId: source.activeRevision!.id, revisionNumber: source.activeRevision!.number,
        page: chunk.page, heading: chunk.heading, lineStart: chunk.lineStart, lineEnd: chunk.lineEnd,
        excerpt: chunk.text, cited: false,
      });
    }
  }
  return {
    mode: 'keyword', evidence: passages.length ? 'matched' : 'none', passages, omittedPassages: 0,
    unavailableSources: ids.filter(id => !available.some(source => source.id === id)).map(id => ({ id })),
    invalidCitations: [],
  };
}

export function mockKnowledge(cmd: string, args: Record<string, unknown>, emit: (event: string, data: unknown) => void): unknown {
  const id = String(args.id ?? '');
  const path = String(args.path ?? '');
  switch (cmd) {
    case 'ai_knowledge_sources': {
      const query = String(args.query ?? '').toLowerCase();
      return sources.filter(source => source.name.toLowerCase().includes(query));
    }
    case 'ai_knowledge_source': return find(id);
    case 'ai_knowledge_import': {
      const name = fileName(path);
      const kind = kindOf(name);
      if (!kind) throw fail('unsupported_format', `${name} is not a supported file type.`);
      const existing = sources.find(source => source.name === name);
      if (existing && args.onDuplicate !== 'keep_both') throw fail('duplicate', `This document is already imported as ${existing.name}.`);
      const pendingRevision = revision(0, 'queued');
      const source: Stored = { id: crypto.randomUUID(), name, kind, createdAt: now(), updatedAt: now(), activeRevision: null, latestRevision: pendingRevision, usedBy: [], chunks: [], revisions: [] };
      sources = [source, ...sources];
      return ingest(source, path, emit);
    }
    case 'ai_knowledge_replace': return /same/i.test(path) ? { unchanged: true } : ingest(find(id), path, emit);
    case 'ai_knowledge_reindex': return ingest(find(id), find(id).name, emit);
    case 'ai_knowledge_delete': {
      const source = find(id);
      if (source.name !== args.confirmName) throw fail('invalid_input', 'Confirmation must match the source name.');
      sources = sources.filter(item => item.id !== id);
      return { ok: true, draftsUpdated: source.usedBy.filter(use => use.inDraft).length };
    }
    case 'ai_knowledge_preview': {
      const source = find(id);
      if (!source.activeRevision) throw fail('not_found', 'This source has no indexed content yet.');
      return { revision: source.activeRevision, total: source.chunks.length, chunks: source.chunks };
    }
    case 'ai_knowledge_search': {
      const ids = (args.sourceIds as string[] | undefined) ?? sources.map(source => source.id);
      const { mode, evidence, passages } = mockRetrieve(ids, String(args.query ?? ''));
      return { mode, evidence, passages };
    }
    default: throw fail('internal', `Preview command unavailable: ${cmd}`);
  }
}

export function cancelMockKnowledge(opId: string): boolean {
  const cancel = pending.get(opId);
  cancel?.();
  return !!cancel;
}
