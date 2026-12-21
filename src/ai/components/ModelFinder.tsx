import { useState } from 'react';
import { Button, Card, Confirm, Field, Modal, Notice, Pill, SectionTitle, Select } from '../../components/ui';
import { aiModelImport, aiModelInspect, aiModelPull, aiModelSearch, aiOpCancel, pickModelFile } from '../api';
import { errorCode, requestErrorText } from '../errors';
import { useAi } from '../store';
import type { ModelInfo, Op } from '../types';
import { bytes, primary } from './shared';

const known = (value?: string | null) => value || 'Unknown';
const SOURCE: Record<ModelInfo['source'], string> = { ollama: 'Ollama library', huggingface: 'Hugging Face', catalog: 'Recommended' };

/** Why a download should be blocked, using only values the engine actually measured. */
export function diskProblem(info: Pick<ModelInfo, 'downloadBytes' | 'diskFreeBytes'>): string | undefined {
  if (info.downloadBytes == null || info.diskFreeBytes == null) return undefined;
  if (info.diskFreeBytes >= info.downloadBytes * 1.1) return undefined;
  return `This download needs about ${bytes(info.downloadBytes)} and ${bytes(info.diskFreeBytes)} is free.`;
}

function Facts({ info }: { info: ModelInfo }) {
  const compatibility = info.compatibility;
  return (
    <dl className="mt-2 grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm">
      <dt className="text-ink2">Source</dt><dd>{SOURCE[info.source]}</dd>
      <dt className="text-ink2">Download size</dt><dd>{bytes(info.downloadBytes)}</dd>
      <dt className="text-ink2">Format</dt><dd dir="ltr" className="text-start">{known(info.format)}{info.quantization ? ` · ${info.quantization}` : ''}</dd>
      <dt className="text-ink2">Architecture</dt><dd dir="ltr" className="text-start">{known(info.architecture)}</dd>
      <dt className="text-ink2">Estimated memory</dt><dd>{info.estRamBytes == null ? 'Unknown' : `About ${bytes(info.estRamBytes)} (estimate)`}</dd>
      <dt className="text-ink2">Runtime</dt><dd>Ollama</dd>
      <dt className="text-ink2">Revision</dt><dd dir="ltr" className="break-all text-start">{known(info.revision)}</dd>
      <dt className="text-ink2">License</dt>
      <dd>
        {info.license?.url
          ? <a className="ai-link" href={info.license.url} target="_blank" rel="noopener noreferrer">{info.license.name}</a>
          : known(info.license?.name)}
        {' · '}Check the license before commercial use.
      </dd>
      <dt className="text-ink2">Compatibility</dt>
      <dd>{compatibility ? `${compatibility.verdict}. ${compatibility.reasons.join(' ')}` : 'Unknown'}</dd>
    </dl>
  );
}

function ModelCard({ info, op, onDownload, onPick }: {
  info: ModelInfo;
  op?: Op;
  onDownload: () => void;
  onPick: (name: string) => void;
}) {
  const active = op && (op.state === 'running' || op.state === 'queued');
  return (
    <Card className="p-4" data-testid="model-result">
      <div className="flex flex-wrap items-start gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h3 dir="ltr" className="break-all font-semibold">{info.name}</h3>
            {info.runnable === null
              ? <Pill tone="wait">Not checked yet</Pill>
              : info.runnable ? <Pill tone="ok">Can run with Ollama</Pill> : <Pill tone="bad">Not supported</Pill>}
            {info.gated && <Pill tone="wait">Gated</Pill>}
          </div>
          {info.runnable === false && info.unsupportedReason && <p className="mt-1 text-sm text-bad">{info.unsupportedReason}</p>}
          <Facts info={info} />
          <a className="ai-link mt-1 inline-block text-sm" href={info.sourceUrl} target="_blank" rel="noopener noreferrer">Model source</a>
        </div>
        {info.runnable === null && <Button size="sm" onClick={() => onPick(info.name)}>Check this model</Button>}
        {info.runnable && (active
          ? <Button size="sm" onClick={() => void aiOpCancel(op.opId)}>Cancel download</Button>
          : <Button size="sm" className={primary} onClick={onDownload}>{op?.state === 'failed' ? 'Retry download' : 'Review download'}</Button>)}
      </div>
      {info.ggufFiles && info.ggufFiles.length > 1 && (
        <div className="mt-3">
          <p className="text-sm font-medium">Choose a file to see its size and download it</p>
          <div className="mt-1 flex flex-wrap gap-2">
            {info.ggufFiles.map(file => {
              const quant = file.name.match(/[._-]((?:Q|IQ)\d[A-Za-z0-9_]*)\.gguf$/i)?.[1];
              return quant
                ? <Button key={file.name} size="sm" onClick={() => onPick(`${info.name.split(':')[0]}:${quant}`)}>{quant} · {bytes(file.bytes)}</Button>
                : <span key={file.name} dir="ltr" className="text-sm text-ink2">{file.name}</span>;
            })}
          </div>
        </div>
      )}
      {op && (
        <div className="mt-3 text-sm" role="status">
          {op.state === 'running'
            ? `${op.status ?? 'Downloading'}: ${bytes(op.completedBytes)} of ${bytes(op.totalBytes)}`
            : op.state}
          {op.error && ` · ${requestErrorText(op.error)}`}
          {active && op.totalBytes != null && <progress className="mt-2 block w-full" value={op.completedBytes ?? 0} max={op.totalBytes} />}
        </div>
      )}
    </Card>
  );
}

function ReviewDownload({ info, onClose }: { info: ModelInfo; onClose: () => void }) {
  const refresh = useAi(state => state.refresh);
  const blocked = diskProblem(info);
  if (blocked) {
    return (
      <Modal title="Not enough disk space" onClose={onClose} footer={<Button onClick={onClose}>Close</Button>}>
        <p>{blocked} Nothing was downloaded.</p>
      </Modal>
    );
  }
  return (
    <Confirm
      title="Review download"
      action="Download"
      onClose={onClose}
      onConfirm={async () => {
        await aiModelPull(info.name);
        await refresh(['models']);
      }}
    >
      <p dir="ltr" className="break-all text-start font-medium">{info.name}</p>
      <Facts info={info} />
      <p className="mt-3 text-sm">
        Destination: <span dir="ltr">{info.destination || 'The folder Ollama is set to use'}</span>
        {info.diskFreeBytes != null ? ` · ${bytes(info.diskFreeBytes)} free` : ' · Free space unknown'}
      </p>
      {info.compatibility?.verdict === 'unlikely' && (
        <Notice tone="warn" title="This model may not run well here" className="mt-3">
          It may be larger than this computer's available memory, and could slow hosted websites while loaded.
        </Notice>
      )}
      <p className="mt-3 text-sm text-ink2">
        Ollama checks file digests during the download. That confirms the files arrived intact, not who published them. Installing a model does not mean it is suitable for customer support.
      </p>
    </Confirm>
  );
}

function ImportDialog({ path, onClose }: { path: string; onClose: () => void }) {
  const fallback = (path.split(/[\\/]/).pop() ?? '').replace(/\.gguf$/i, '').toLowerCase().replace(/[^a-z0-9._-]+/g, '-').replace(/^[-.]+/, '');
  const [name, setName] = useState(fallback);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setBusy(true);
    setError('');
    try {
      await aiModelImport(path, name.trim());
      onClose();
    } catch (e) {
      setError(requestErrorText(e));
      setBusy(false);
    }
  };
  return (
    <Modal
      title="Import GGUF file"
      onClose={onClose}
      footer={(
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button className={primary} busy={busy} disabled={!name.trim()} onClick={() => void submit()}>Import</Button>
        </>
      )}
    >
      <div className="grid gap-3">
        {error && <Notice tone="bad" title="Import did not start">{error}</Notice>}
        <p dir="ltr" className="break-all text-start text-sm">{path}</p>
        <Field label="Model name" dir="ltr" value={name} hint="Lowercase letters, numbers, dots and dashes." onChange={event => setName(event.target.value)} />
        <p className="text-sm text-ink2">
          Ollama stores its own copy, so you will need free space for the whole file. Your original file is not changed, and removing the model later does not delete it.
        </p>
      </div>
    </Modal>
  );
}

export function ModelFinder() {
  const ops = useAi(state => state.ops);
  const [query, setQuery] = useState('');
  const [identifier, setIdentifier] = useState('');
  const [source, setSource] = useState('all');
  const [runnableOnly, setRunnableOnly] = useState(false);
  const [results, setResults] = useState<ModelInfo[]>();
  const [inspected, setInspected] = useState<ModelInfo>();
  const [reviewing, setReviewing] = useState<ModelInfo>();
  const [importing, setImporting] = useState<string>();
  const [searchError, setSearchError] = useState('');
  const [identifierError, setIdentifierError] = useState('');
  const [busy, setBusy] = useState<'search' | 'inspect'>();

  const search = async () => {
    if (!query.trim()) return;
    setBusy('search');
    setSearchError('');
    try {
      setResults(await aiModelSearch(query.trim()));
    } catch (e) {
      setSearchError(requestErrorText(e));
    } finally {
      setBusy(undefined);
    }
  };
  const inspect = async (name: string) => {
    if (!name.trim()) return;
    setBusy('inspect');
    setIdentifierError('');
    setInspected(undefined);
    try {
      setInspected(await aiModelInspect(name.trim()));
    } catch (e) {
      const code = errorCode(e);
      setIdentifierError(code === 'source_unavailable' ? 'The model source could not be reached. Check your connection and try again.' : requestErrorText(e));
    } finally {
      setBusy(undefined);
    }
  };
  const lastOp = (name: string) => Object.values(ops).filter(op => op.model === name).slice(-1)[0];
  const pick = (name: string) => {
    setIdentifier(name);
    void inspect(name);
  };
  const shown = results?.filter(item => (source === 'all' || item.source === source) && (!runnableOnly || item.runnable));

  return (
    <>
      <SectionTitle title="Find a model" />
      <p className="mb-3 text-sm text-ink2">
        Hostify runs models through Ollama, so a model must be a format Ollama can load. Public availability does not mean open source or free for commercial use. Check each license.
      </p>
      <Card className="mb-3 p-4">
        <form className="flex flex-wrap items-end gap-2" onSubmit={event => { event.preventDefault(); void inspect(identifier); }}>
          <div className="min-w-60 flex-1">
            <Field
              label="Model name"
              dir="ltr"
              hint="An Ollama name like llama3.2:1b, or hf.co/owner/repo:Q4_K_M. Inspecting downloads nothing."
              value={identifier}
              error={identifierError}
              onChange={event => setIdentifier(event.target.value)}
            />
          </div>
          <Button type="submit" busy={busy === 'inspect'} disabled={!identifier.trim()}>Inspect</Button>
          <Button onClick={() => void pickModelFile().then(path => path && setImporting(path))}>Import GGUF file</Button>
        </form>
      </Card>
      {inspected && (
        <div className="mb-3">
          <ModelCard info={inspected} op={lastOp(inspected.name)} onDownload={() => setReviewing(inspected)} onPick={pick} />
        </div>
      )}
      <Card className="mb-3 p-4">
        <form className="flex flex-wrap items-end gap-2" onSubmit={event => { event.preventDefault(); void search(); }}>
          <div className="min-w-60 flex-1">
            <Field
              label="Search models"
              hint="Searches the recommended list and GGUF models on Hugging Face. Your search words are sent to Hugging Face."
              value={query}
              onChange={event => setQuery(event.target.value)}
            />
          </div>
          <Button type="submit" busy={busy === 'search'} disabled={!query.trim()}>Search</Button>
        </form>
        {results && (
          <div className="mt-3 flex flex-wrap items-center gap-4">
            <Select label="Source" value={source} onChange={event => setSource(event.target.value)}>
              <option value="all">All</option>
              <option value="catalog">Recommended</option>
              <option value="huggingface">Hugging Face</option>
            </Select>
            <label className="flex items-center gap-2 text-[13px] text-ink2">
              <input type="checkbox" checked={runnableOnly} onChange={event => setRunnableOnly(event.target.checked)} />
              Only models that can run
            </label>
          </div>
        )}
      </Card>
      {searchError && <Notice tone="bad" title="Search failed" className="mb-3">{searchError === 'The request failed. Check Ollama and try again.' ? 'The model source could not be reached.' : searchError}</Notice>}
      {shown && (
        <div className="mb-6 grid gap-3">
          {shown.length === 0 && <p className="text-sm text-ink2">No models match.</p>}
          {shown.map(info => (
            <ModelCard
              key={`${info.source}:${info.name}`}
              info={info}
              op={lastOp(info.name)}
              onDownload={() => setReviewing(info)}
              onPick={pick}
            />
          ))}
        </div>
      )}
      {reviewing && <ReviewDownload info={reviewing} onClose={() => setReviewing(undefined)} />}
      {importing && <ImportDialog path={importing} onClose={() => setImporting(undefined)} />}
    </>
  );
}
