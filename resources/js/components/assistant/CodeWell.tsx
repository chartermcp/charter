import { CopyIcon } from '../console/icons';
import { CopyButton, highlightJson } from '../docs/CodeBlock';

const MAX_CHARACTERS = 20_000;

interface Props {
    text: string;
    label: string;
    json?: boolean;
}

/** Monospace code on a dark background, with a Copy button. */
export function CodeWell({ text, label, json = false }: Props) {
    const shown = text.length > MAX_CHARACTERS ? text.slice(0, MAX_CHARACTERS) : text;

    return (
        <div className="relative w-full min-w-0 overflow-hidden rounded-[6px] bg-[#0F0A16] text-[#D4D4D8] dark:bg-[#09090B]">
            <pre
                role="region"
                tabIndex={0}
                aria-label={label}
                className="focus-ring max-h-[360px] overflow-auto py-2 pr-20 pl-2.5 font-mono text-[12px] leading-[18px] -outline-offset-2"
            >
                <code>{json ? highlightJson(shown) : shown}</code>
            </pre>
            <CopyButton
                text={text}
                label={`Copy ${label.charAt(0).toLowerCase()}${label.slice(1)}`}
                icon={<CopyIcon aria-hidden className="size-3" />}
                className="absolute top-[5px] right-[5px] inline-flex h-6 items-center gap-[5px] rounded-[5px] bg-[#27272A] px-2 text-[11.5px] font-medium text-[#D4D4D8] hover:bg-[#3F3F46] hover:text-[#FAFAFA]"
            />
            {shown.length < text.length && (
                <p className="border-t border-white/10 px-2.5 py-1.5 text-[11.5px] text-[#A1A1AA]">
                    Showing the first {MAX_CHARACTERS.toLocaleString('en-US')} characters.
                </p>
            )}
        </div>
    );
}
