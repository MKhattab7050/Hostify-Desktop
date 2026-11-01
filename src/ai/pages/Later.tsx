import { Notice } from '../../components/ui';
import type { Page } from '../store';
import { Head } from '../components/shared';

const titles: Record<Page, string> = {
  overview: 'Overview',
  chat: 'Chat',
  models: 'Models',
  assistants: 'Assistants',
  knowledge: 'Knowledge',
  api: 'API & integrations',
  remote: 'Remote access',
  activity: 'Activity & usage',
  settings: 'Settings',
};

const later: Partial<Record<Page, string>> = {
  assistants: 'Create reusable assistants with instructions. Instructions do not retrain the model.',
  knowledge: 'Add sources for conversations. Knowledge does not retrain the model.',
  api: 'Connect other applications through an AI API.',
  remote: 'Access AI Studio from another device through a separate gateway.',
  activity: 'Review AI operations and usage.',
};

export function Later({ page }: { page: Page }) {
  return (
    <>
      <Head title={titles[page]} />
      <Notice title="Coming in a later milestone">{later[page]}</Notice>
    </>
  );
}
