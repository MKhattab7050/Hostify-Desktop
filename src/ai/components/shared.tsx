import { Freshness, Skeleton } from '../../components/ui';
import { useAi } from '../store';

export const primary = 'ai-primary';
export const bytes = (n?: number | null) => n == null ? 'Unknown' : `${(n / 1e9).toFixed(1)} GB`;

export function Head({ title, description }: {
  title: string;
  description?: string;
}) {
  return (
    <header className="mb-6">
      <h1 className="font-display text-[28px] font-bold tracking-tight">{title}</h1>
      {description && <p className="mt-1 text-ink2">{description}</p>}
    </header>
  );
}

export function Resource({ name, children }: {
  name: string;
  children: React.ReactNode;
}) {
  const meta = useAi(s => s.meta[name]);
  const refresh = useAi(s => s.refresh);
  return (
    <>
      {meta?.error && (
        <div className="mb-3">
          <Freshness
            at={meta.at}
            error={meta.error}
            onRetry={() => void refresh([name as 'status'])}
          />
        </div>
      )}
      {!meta?.at && meta?.loading ? <Skeleton className="h-24"/> : children}
    </>
  );
}
