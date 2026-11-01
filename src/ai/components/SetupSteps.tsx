import { Check } from 'lucide-react';
import { Button, Card, SectionTitle } from '../../components/ui';
import { useAi } from '../store';
import { primary } from './shared';

type Props = { nextStep: number; go: ReturnType<typeof useAi.getState>['go'] };

export function SetupSteps({ nextStep, go }: Props) {
  return (
    <section>
      <SectionTitle title="Get started"/>
      <Card className="divide-y divide-line">
        {[
          ['1', 'Check this computer', 'Check Ollama and available resources.'],
          ['2', 'Choose a model', 'Review the model details and estimates.'],
          ['3', 'Download', 'Confirm the download size before starting.'],
          ['4', 'Start chatting', 'Choose an installed model and send a message.'],
        ].map(([n, t, d], i) => (
          <div
            key={n}
            className="flex items-center gap-4 p-4"
          >
            <span className="ai-step">
              {i < nextStep ? (
                <Check
                  size={16}
                  aria-label="Done"
                />
              ) : n}
            </span>
            <div className="min-w-0 flex-1">
              <h3 className="font-semibold">
                {t}{' '}
                <span className="text-xs font-normal text-ink2">
                  {i < nextStep ? 'Done' : i === nextStep ? 'Next' : 'Waiting'}
                </span>
              </h3>
              <p className="text-[13px] text-ink2">{d}</p>
            </div>
            {i !== 0 && (
              <Button
                size="sm"
                className={i === nextStep ? primary : undefined}
                onClick={() => go(i === 3 ? 'chat' : 'models')}
              >
                {i === 3 ? 'Open chat' : 'Models'}
              </Button>
            )}
          </div>
        ))}
      </Card>
      <p className="mt-4 text-[13px] text-ink2">
        Later: create assistants, add knowledge, enable remote access, and connect an API.
      </p>
    </section>
  );
}

