import { useState } from 'react';
import { Button, Card, Field, Notice } from '../../components/ui';
import { call, errorText } from '../api';
import { useAi } from '../store';
import type { Settings } from '../types';
import { Head, Resource, primary } from '../components/shared';
export function SettingsPage() {
  const { settings, models, refresh } = useAi();
  const [draft, setDraft] = useState<Settings | undefined>();
  const [err, setErr] = useState('');
  const s = draft ?? settings;
  if (!s)
    return (
      <Resource name="settings">
        <p>Settings unavailable.</p>
      </Resource>
    );
  const update = (patch: Partial<Settings>) => setDraft({ ...s, ...patch });
  const save = async () => {
    try {
      const u = new URL(s.baseUrl);
      if (!['localhost', '127.0.0.1', '[::1]'].includes(u.hostname) || !['http:', 'https:'].includes(u.protocol))
        throw new Error('Use a loopback URL such as http://127.0.0.1:11434.');
      await call('ai_settings_set', { ...s });
      setDraft(undefined);
      await refresh(['settings', 'status']);
    }
    catch (e) {
      setErr(errorText(e));
    }
  };
  return (
    <>
      <Head
        title="Settings"
        description="These settings apply only to AI Studio."
      />
      <Card className="grid max-w-2xl gap-4 p-5">
        <label>
          <input
            type="checkbox"
            checked={s.enabled}
            onChange={e => update({ enabled: e.target.checked })}
          />
          {' '}Enable AI Studio
        </label>
        <Field
          label="Ollama URL (loopback only)"
          value={s.baseUrl}
          onChange={e => update({ baseUrl: e.target.value })}
        />
        <label className="grid gap-1 text-sm font-medium">
          Default model
          <select
            className="ai-input"
            value={s.defaultModel ?? ''}
            onChange={e => update({ defaultModel: e.target.value || undefined })}
          >
            <option value="">None</option>
            {models?.installed.map(m => <option key={m.name}>{m.name}</option>)}
          </select>
        </label>
        {([
          ['maxConcurrent', 'Maximum concurrent requests'],
          ['queueMax', 'Maximum queued requests'],
          ['maxInputChars', 'Maximum input characters'],
          ['maxOutputTokens', 'Maximum output tokens'],
          ['numCtx', 'Context size (larger values use more memory)'],
          ['requestTimeoutSec', 'Timeout (seconds)'],
          ['logRetentionDays', 'Log retention (days)'],
        ] as const).map(([key, label]) => (
          <Field
            key={key}
            type="number"
            min={1}
            label={label}
            value={s[key]}
            onChange={e => update({ [key]: Number(e.target.value) })}
          />
        ))}
        <Field
          label="Keep alive"
          value={s.keepAlive}
          onChange={e => update({ keepAlive: e.target.value })}
        />
        <Field
          label="Conversation retention (days; blank keeps conversations)"
          type="number"
          min={1}
          value={s.conversationRetentionDays ?? ''}
          onChange={e => update({ conversationRetentionDays: e.target.value ? Number(e.target.value) : null })}
        />
        <label>
          <input
            type="checkbox"
            checked={s.hostingPriority}
            onChange={e => update({ hostingPriority: e.target.checked })}
          />
          {' '}Give hosting priority
        </label>
        <label>
          <input
            type="checkbox"
            checked={s.contentLogging}
            onChange={e => update({ contentLogging: e.target.checked })}
          />
          {' '}Log message content
        </label>
        <p className="text-sm text-ink2">
          Content logging is off by default. Enabling it stores message content in logs.
        </p>
        {err && <Notice tone="bad">{err}</Notice>}
        <div>
          <Button
            className={primary}
            onClick={() => void save()}
          >
            Save settings
          </Button>
        </div>
      </Card>
    </>
  );
}
