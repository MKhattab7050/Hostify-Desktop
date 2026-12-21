import type { RefObject } from 'react';
import { MoreHorizontal } from 'lucide-react';
import { call, errorText } from '../api';
import { useAi } from '../store';

type Props = {
  conversation: NonNullable<ReturnType<typeof useAi.getState>['conversation']>;
  menuButton: RefObject<HTMLButtonElement | null>;
  menu: boolean;
  setMenu: (value: boolean) => void;
  menuRef: RefObject<HTMLDivElement | null>;
  closeMenu: () => void;
  open: ReturnType<typeof useAi.getState>['open'];
  refresh: ReturnType<typeof useAi.getState>['refresh'];
  setErr: (value: string) => void;
  exportFile: (format: 'md' | 'json') => Promise<void>;
  setDeleting: (value: boolean) => void;
};

export function ConversationMenu({
  conversation, menuButton, menu, setMenu, menuRef, closeMenu, open, refresh, setErr, exportFile, setDeleting,
}: Props) {
  return (
    <div className="ai-menu-wrap">
      <button
        ref={menuButton}
        type="button"
        className="ai-icon-button"
        aria-label="Conversation actions"
        title="Conversation actions"
        aria-haspopup="menu"
        aria-expanded={menu}
        onClick={() => setMenu(!menu)}
      >
        <MoreHorizontal size={18}/>
      </button>
      {menu && (
        <div
          ref={menuRef}
          role="menu"
          className="ai-menu"
          onKeyDown={e => {
            if (e.key === 'Escape') {
              e.preventDefault();
              closeMenu();
            }
            else if (['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key)) {
              e.preventDefault();
              const items = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>('[role=menuitem]'));
              const i = items.indexOf(document.activeElement as HTMLButtonElement);
              items[e.key === 'Home' ? 0 : e.key === 'End' ? items.length - 1 :
                (i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus();
            }
          }}
          onBlur={e => {
            if (!e.currentTarget.contains(e.relatedTarget) && e.relatedTarget !== menuButton.current)
              setMenu(false);
          }}
        >
          {[
            ['Rename', () => {
              const title = window.prompt('Conversation name', conversation.title);
              if (title?.trim())
                void call('ai_conversation_rename', { id: conversation.id, title: title.trim() })
                  .then(() => { void open(conversation.id); void refresh(['conversations']); })
                  .catch(e => setErr(errorText(e)));
            }],
            ['Export Markdown', () => void exportFile('md')],
            ['Export JSON', () => void exportFile('json')],
            ['Delete', () => setDeleting(true)],
          ].map(([label, action]) => (
            <button
              key={label as string}
              role="menuitem"
              onClick={() => { closeMenu(); (action as () => void)(); }}
            >
              {label as string}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
