import { SetupSteps } from '../components/SetupSteps';
import { HardwarePanel } from '../components/HardwarePanel';
import { useState } from 'react';
import { Button, Notice } from '../../components/ui';
import { useAi } from '../store';
import { Head, Resource, primary } from '../components/shared';
export function Overview() {
  const { status, hardware, models, go, refresh, ops } = useAi();
  const [benchmarkError, setBenchmarkError] = useState('');
  const nextStep = !status?.runtime.reachable ? 0 : !models?.installed.length ? 1 : 3;
  const benchmark = Object.values(ops).filter(op => op.kind === 'benchmark').slice(-1)[0];
  return (
    <>
      <Head
        title="AI Studio"
        description="Connect a local model and start a conversation."
      />
      <Resource name="status">
        <Notice
          tone={status?.runtime.reachable ? 'ok' : 'warn'}
          title={!status ? 'Ollama status unavailable' :
            status.runtime.reachable ? 'Ollama connected' : 'Ollama not found'}
          action={
            <Button
              className={nextStep === 0 ? primary : undefined}
              onClick={() => void refresh(['status', 'hardware', 'models'])}
            >
              Check again
            </Button>
          }
        >
          <p>Hostify connects to Ollama and never changes an Ollama you installed.</p>
          {status && !status.runtime.reachable && (
            <a
              className="ai-link"
              href="https://ollama.com/download"
              target="_blank"
              rel="noopener noreferrer"
            >
              Get Ollama from ollama.com
            </a>
          )}
        </Notice>
      </Resource>
      <div className="mt-6 grid gap-6 lg:grid-cols-[1.2fr_1fr]">
        <SetupSteps
          nextStep={nextStep}
          go={go}
        />
        <HardwarePanel
          hardware={hardware}
          models={models}
          benchmark={benchmark}
          benchmarkError={benchmarkError}
          setBenchmarkError={setBenchmarkError}
        />
      </div>
    </>
  );
}
