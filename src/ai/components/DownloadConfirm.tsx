import { Confirm } from '../../components/ui';
import { call } from '../api';
import { useAi } from '../store';
import { bytes } from './shared';

type Props = {
  confirm: { kind: 'pull' | 'delete'; name: string; size?: number };
  setConfirm: (value: undefined) => void;
  refresh: ReturnType<typeof useAi.getState>['refresh'];
};

export function DownloadConfirm({ confirm, setConfirm, refresh }: Props) {
  return (
    <Confirm
      title={confirm.kind === 'pull' ? 'Download model' : 'Delete model'}
      action={confirm.kind === 'pull' ? 'Download' : 'Delete model'}
      typeName={confirm.kind === 'delete' ? confirm.name : undefined}
      onClose={() => setConfirm(undefined)}
      onConfirm={async () => {
        await call(
          confirm.kind === 'pull' ? 'ai_model_pull' : 'ai_model_delete',
          confirm.kind === 'pull' ? { name: confirm.name } : { name: confirm.name, confirmName: confirm.name },
        );
        await refresh(['models', 'catalog']);
      }}
    >
      {confirm.kind === 'pull'
        ? `Download ${confirm.name}? Download size: ${bytes(confirm.size)}.`
        : `Delete ${confirm.name} from this computer?`}
    </Confirm>
  );
}
