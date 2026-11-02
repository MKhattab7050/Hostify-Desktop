import { ModelRow } from '../components/ModelRow';
import { DownloadConfirm } from '../components/DownloadConfirm';
import { ModelFinder } from '../components/ModelFinder';
import { useState } from 'react';
import { Button, Card, Notice, SectionTitle, Select } from '../../components/ui';
import { call, errorText } from '../api';
import { useAi } from '../store';
import { Head, Resource, bytes, primary } from '../components/shared';
export function Models() {
  const { catalog, models, ops, refresh } = useAi();
  const [confirm, setConfirm] = useState<{
    kind: 'pull' | 'delete';
    name: string;
    size?: number;
  }>();
  const [err, setErr] = useState('');
  const [capability, setCapability] = useState('all');
  const installed = models?.installed.filter(m => capability === 'all' || m.capabilities?.declared?.includes(capability));
  const run = async (cmd: string, args: Record<string, unknown>) => {
    setErr('');
    try {
      await call(cmd, args);
      await refresh(['models', 'catalog']);
    }
    catch (e) {
      setErr(errorText(e));
    }
  };
  return (
    <>
      <Head
        title="Models"
        description="Review a model before downloading it to this computer."
      />
      {err && (
        <Notice
          tone="bad"
          title="Action failed"
        >
          {err}
        </Notice>
      )}
      <p className="mb-4 text-sm text-ink2">
        Download size, disk use and estimated memory are different. Estimates are conservative and unverified.
      </p>
      <SectionTitle title="Installed">
        <Select label="Capability" value={capability} onChange={event => setCapability(event.target.value)}>
          <option value="all">Any</option>
          <option value="completion">Chat</option>
          <option value="embedding">Embeddings</option>
          <option value="vision">Vision</option>
          <option value="tools">Tools</option>
        </Select>
      </SectionTitle>
      <Resource name="models">
        <Card className="mb-6 p-4">
          {models && installed?.length ? installed.map(m => (
            <ModelRow
              key={m.name}
              m={m}
              models={models}
              run={run}
              setConfirm={setConfirm}
              refresh={refresh}
            />
          )) : <p className="text-ink2">{models?.installed.length ? 'No installed model declares this capability.' : 'No models installed yet.'}</p>}
        </Card>
      </Resource>
      <ModelFinder />
      <SectionTitle title="Recommended"/>
      <Resource name="catalog">
        <div className="grid gap-3">
          {catalog?.map(m => {
            const op = Object.values(ops).filter(o => o.model === m.id).slice(-1)[0];
            const active = op && (op.state === 'running' || op.state === 'queued');
            return (
              <Card
                key={m.id}
                className="p-4"
              >
                <div className="flex flex-wrap items-start gap-4">
                  <div className="min-w-0 flex-1">
                    <h3 className="font-semibold">{m.name}</h3>
                    <p className="text-sm text-ink2">{m.purpose}</p>
                    <p className="mt-2 text-sm">
                      {m.paramsB ?? 'Unknown'}B parameters · {m.quantization ?? 'Unknown quantization'} · Context{' '}
                      {m.contextMax?.toLocaleString() ?? 'Unknown'}
                    </p>
                    <p className="mt-1 text-sm text-ink2">
                      Download: {bytes(m.downloadBytes)} · Disk: Unknown · Estimated memory: {bytes(m.estRamBytes)}
                    </p>
                    <p className="mt-1 text-sm text-ink2">
                      Compatibility: {m.compatibility.verdict}. {m.compatibility.reasons.join(' ')}
                    </p>
                    <p className="mt-1 text-sm text-ink2">
                      <a
                        className="ai-link"
                        href={m.license.url}
                        target="_blank"
                        rel="noopener noreferrer"
                      >
                        {m.license.name}
                      </a> · {m.license.commercialNote}{' '}
                      <a
                        className="ai-link"
                        href={m.sourceUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                      >
                        Model source
                      </a>
                    </p>
                  </div>
                  {active ? (
                    <Button
                      size="sm"
                      onClick={() => void run('ai_op_cancel', { opId: op.opId })}
                    >
                      Cancel download
                    </Button>
                  ) : (
                    <Button
                      size="sm"
                      className={primary}
                      disabled={m.installed}
                      onClick={() => setConfirm({ kind: 'pull', name: m.id, size: m.downloadBytes })}
                    >
                      {m.installed ? 'Installed' : op?.state === 'failed' ? 'Retry download' : 'Download'}
                    </Button>
                  )}
                </div>
                {op && (
                  <div
                    className="mt-3 text-sm"
                    role="status"
                  >
                    {op.state === 'running'
                      ? `Downloading: ${bytes(op.completedBytes)} of ${bytes(op.totalBytes)}` : op.state}
                    {op.error && ` · ${op.error.message}`}
                    {active && op.totalBytes != null && (
                      <progress
                        className="mt-2 block w-full"
                        value={op.completedBytes ?? 0}
                        max={op.totalBytes}
                      />
                    )}
                  </div>
                )}
              </Card>
            );
          })}
        </div>
      </Resource>
      {confirm && <DownloadConfirm
        confirm={confirm}
        setConfirm={setConfirm}
        refresh={refresh}
      />}
    </>
  );
}
