import { createElement as h } from 'react';
export function SafeMarkdown({ text }: {
    text: string;
}) {
    return h('div', { className: 'ai-markdown' }, ...text.split(/(```[\s\S]*?```)/g).map((part, i) => {
        if (part.startsWith('```')) {
            const code = part.slice(3, -3).replace(/^[^\n]*\n/, '');
            return h('pre', { key: i }, h('button', { type: 'button', onClick: () => void navigator.clipboard.writeText(code) }, 'Copy code'), h('code', null, code));
        }
        return h('p', { key: i }, ...part.split(/(\[[^\]]+\]\([^)]+\))/g).map((piece, j) => {
            const m = piece.match(/^\[([^\]]+)\]\(([^)]+)\)$/);
            if (!m)
                return piece;
            try {
                const url = new URL(m[2]);
                if (!['http:', 'https:', 'mailto:'].includes(url.protocol))
                    return m[1];
                return h('a', { key: j, href: url.href, target: '_blank', rel: 'noopener noreferrer' }, m[1]);
            }
            catch {
                return m[1];
            }
        }));
    }));
}
