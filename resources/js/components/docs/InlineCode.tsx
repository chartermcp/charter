import type { ReactNode } from 'react';

const codeClass =
    'rounded-[5px] border border-line bg-surface px-1.5 py-px font-mono text-[0.88em] font-medium break-words text-foreground';

export function Code({ children }: { children: ReactNode }) {
    return <code className={codeClass}>{children}</code>;
}

/** Render `backtick` spans in docs prose as inline code. Unpaired backticks stay as text. */
export function InlineCode({ text }: { text: string }) {
    const parts = text.split(/(`[^`\n]+`)/g);

    return parts.map((part, index) => {
        if (part.length > 2 && part.startsWith('`') && part.endsWith('`')) {
            return <Code key={index}>{part.slice(1, -1)}</Code>;
        }
        return part;
    });
}
