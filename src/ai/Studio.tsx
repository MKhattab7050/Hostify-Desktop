import { Button, Notice } from '../components/ui';
import { call } from './api';
import { engineNotice } from './errors';
import { Head, Resource, primary } from './components/shared';
import { Assistants } from './pages/Assistants';
import { Chat } from './pages/Chat';
import { Integrations } from './pages/Integrations';
import { Knowledge } from './pages/Knowledge';
import { Later } from './pages/Later';
import { Models } from './pages/Models';
import { Overview } from './pages/Overview';
import { RemotePage } from './pages/Remote';
import { SettingsPage } from './pages/Settings';
import { useAi } from './store';

export function Studio() {
  const { page, settings, refresh, meta } = useAi();

  if (settings?.enabled === false) {
    return (
      <>
        <Head title="AI Studio is disabled" description="Hosting continues independently." />
        <Button className={primary} onClick={() => void call('ai_settings_set', { ...settings, enabled: true }).then(() => refresh())}>
          Enable AI Studio
        </Button>
      </>
    );
  }

  return (
    <div className={`ai-workspace mx-auto max-w-[1080px] ${page === 'chat' ? 'ai-workspace-chat' : ''}`}>
      {!settings && meta.settings?.error && (
        <Resource name="settings">
          <Notice tone="bad" title={engineNotice(meta.settings.error).title}>
            {engineNotice(meta.settings.error).body}
          </Notice>
        </Resource>
      )}
      {page === 'overview' ? <Overview />
        : page === 'models' ? <Models />
          : page === 'chat' ? <Chat />
            : page === 'assistants' ? <Assistants />
            : page === 'knowledge' ? <Knowledge />
            : page === 'api' ? <Integrations />
            : page === 'remote' ? <RemotePage />
            : page === 'settings' ? <SettingsPage />
              : <Later page={page} />}
    </div>
  );
}

