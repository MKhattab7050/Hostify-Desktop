import { Button } from '../../components/ui';
import { useAi } from '../store';
import { bytes } from './shared';

type Props = {
  m: NonNullable<ReturnType<typeof useAi.getState>['models']>['installed'][number];
  models: NonNullable<ReturnType<typeof useAi.getState>['models']>;
  run: (cmd: string, args: Record<string, unknown>) => Promise<void>;
  setConfirm: (value: { kind: 'pull' | 'delete'; name: string; size?: number }) => void;
  refresh: ReturnType<typeof useAi.getState>['refresh'];
};

export function ModelRow({ m, models, run, setConfirm, refresh }: Props) {
  return (
    <div className="flex flex-wrap items-center gap-2 py-2">
      <div className="min-w-40 flex-1">
        <strong>{m.name}</strong>
        <p className="text-sm text-ink2">
          {models.loaded.some(x => x.name === m.name) ? 'Loaded' : 'Installed'} · Disk: {bytes(m.sizeBytes)}
          {models.defaultModel === m.name ? ' · Default' : ''}
        </p>
      </div>
      <Button
        size="sm"
        onClick={() => void run(models.loaded.some(x => x.name === m.name) ? 'ai_model_unload' : 'ai_model_load',
          { name: m.name })}
      >
        {models.loaded.some(x => x.name === m.name) ? 'Unload' : 'Load'}
      </Button>
      <Button
        size="sm"
        onClick={() => void run('ai_settings_set', { ...useAi.getState().settings, defaultModel: m.name })
          .then(() => refresh(['settings', 'models']))}
      >
        Set default
      </Button>
      <Button
        size="sm"
        variant="danger"
        onClick={() => setConfirm({ kind: 'delete', name: m.name })}
      >
        Delete
      </Button>
    </div>
  );
}
