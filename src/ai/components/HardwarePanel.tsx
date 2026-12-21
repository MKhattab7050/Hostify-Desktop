import { Button, Card, SectionTitle } from '../../components/ui';
import { call, errorText } from '../api';
import { useAi } from '../store';
import { Resource, bytes } from './shared';

type Props = {
  hardware: ReturnType<typeof useAi.getState>['hardware'];
  models: ReturnType<typeof useAi.getState>['models'];
  benchmark: ReturnType<typeof useAi.getState>['ops'][string] | undefined;
  benchmarkError: string;
  setBenchmarkError: (value: string) => void;
};

export function HardwarePanel({ hardware, models, benchmark, benchmarkError, setBenchmarkError }: Props) {
  return (
    <section>
      <SectionTitle title="This computer"/>
      <Resource name="hardware">
        <Card className="p-4">
          <dl className="grid grid-cols-2 gap-x-4 gap-y-4 text-sm">
            {[
              ['OS / architecture', hardware ? `${hardware.os} / ${hardware.arch}` : 'Unknown'],
              ['RAM total / available', hardware
                ? `${bytes(hardware.ramTotalBytes)} / ${bytes(hardware.ramAvailableBytes)}` : 'Unknown'],
              ['GPU / VRAM', hardware?.gpus.length
                ? hardware.gpus.map(g =>
                  `${g.name} / ${g.vramBytes == null ? 'Not detected' : bytes(g.vramBytes)}`).join(', ')
                : 'Not detected'],
              ['Disk free', bytes(hardware?.diskFreeBytes)],
            ].map(([k, v]) => (
              <div key={k}>
                <dt className="text-ink3">{k}</dt>
                <dd className="mt-1 font-semibold">{v}</dd>
              </div>
            ))}
          </dl>
          {hardware?.notes.map(n => (
            <p
              className="mt-3 text-[13px] text-ink2"
              key={n}
            >
              {n}
            </p>
          ))}
          <p className="mt-4 text-[13px] text-ink2">Benchmark measures a model on this PC.</p>
          <Button
            size="sm"
            className="mt-2"
            disabled={!models?.installed.length}
            onClick={() => {
              setBenchmarkError('');
              void call('ai_benchmark', { model: models?.installed[0]?.name })
                .catch(e => setBenchmarkError(errorText(e)));
            }}
          >
            Measure on this PC
          </Button>
          {benchmark && (
            <p
              role="status"
              className="mt-2 text-sm"
            >
              Benchmark: {benchmark.status ?? benchmark.state}{benchmark.error && ` · ${benchmark.error.message}`}
            </p>
          )}
          {benchmarkError && (
            <p
              role="alert"
              className="mt-2 text-sm text-bad"
            >
              {benchmarkError}
            </p>
          )}
        </Card>
      </Resource>
    </section>
  );
}
