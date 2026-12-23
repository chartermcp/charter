/**
 * A small Markdown parser for Assistant answers. It produces plain data, so HTML in a reply is only
 * ever text, and it accepts the unfinished Markdown that arrives while a reply streams.
 */

export type Inline =
    | { type: 'text'; text: string }
    | { type: 'code'; text: string }
    | { type: 'strong' | 'em' | 'del'; children: Inline[] }
    | { type: 'link'; href: string; children: Inline[] }
    | { type: 'break' };

export type Align = 'left' | 'center' | 'right' | null;

export type Block =
    | { type: 'paragraph'; children: Inline[] }
    | { type: 'heading'; level: number; children: Inline[] }
    | { type: 'code'; language: string; text: string }
    | { type: 'list'; ordered: boolean; start: number; items: Block[][] }
    | { type: 'quote'; children: Block[] }
    | { type: 'table'; align: Align[]; header: Inline[][]; rows: Inline[][][] }
    | { type: 'rule' };

const MAX_DEPTH = 8;

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^\s`]*)[^`]*$/;
const HEADING = /^ {0,3}(#{1,6})\s+(.*?)(?:\s+#+)?\s*$/;
const RULE = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const LIST_ITEM = /^(\s*)([-*+]|\d{1,9}[.)])(?:\s+(.*)|\s*)$/;
const QUOTE = /^ {0,3}>\s?(.*)$/;
const DELIMITER_CELL = /^:?-+:?$/;

/** Web, mail and same-site links only. Anything else, such as `javascript:`, is shown as text. */
export function safeHref(raw: string): string | null {
    const href = raw.trim();
    if (/[\s\\\p{Cc}]/u.test(href)) {
        return null;
    }
    if (/^\/(?!\/)/.test(href) || /^mailto:[^@]+@[^@]+$/i.test(href)) {
        return href;
    }
    if (!/^https?:\/\//i.test(href)) {
        return null;
    }
    try {
        return new URL(href).href;
    } catch {
        return null;
    }
}

export function plainText(nodes: Inline[]): string {
    return nodes
        .map((node) => {
            switch (node.type) {
                case 'text':
                case 'code':
                    return node.text;
                case 'break':
                    return ' ';
                default:
                    return plainText(node.children);
            }
        })
        .join('');
}

function closingBracket(source: string, start: number, open: string, close: string): number {
    let depth = 0;
    for (let index = start; index < source.length; index++) {
        const char = source[index];
        if (char === '\\') {
            index++;
        } else if (char === open) {
            depth++;
        } else if (char === close && --depth === 0) {
            return index;
        }
    }
    return -1;
}

const EMPHASIS: { marker: string; type: 'strong' | 'em' | 'del' }[] = [
    { marker: '**', type: 'strong' },
    { marker: '__', type: 'strong' },
    { marker: '~~', type: 'del' },
    { marker: '*', type: 'em' },
    { marker: '_', type: 'em' },
];

function closingMarker(source: string, from: number, marker: string): number {
    let index = source.indexOf(marker, from);
    while (index !== -1) {
        const before = source[index - 1] ?? '';
        const after = source[index + marker.length] ?? '';
        const doubled = marker.length === 1 && (after === marker || before === marker);
        const insideWord = marker.startsWith('_') && /\w/.test(after);
        if (index > from && !/\s/.test(before) && before !== '\\' && !doubled && !insideWord) {
            return index;
        }
        index = source.indexOf(marker, index + marker.length);
    }
    return -1;
}

export function parseInline(source: string, partial = false, depth = 0): Inline[] {
    const nodes: Inline[] = [];
    let buffer = '';
    let index = 0;

    const push = (node: Inline) => {
        if (buffer !== '') {
            nodes.push({ type: 'text', text: buffer });
            buffer = '';
        }
        nodes.push(node);
    };

    while (index < source.length) {
        const rest = source.slice(index, index + 2);
        const char = rest.charAt(0);

        if (char === '\\' && /[!-/:-@[-`{-~]/.test(rest.charAt(1))) {
            buffer += rest.charAt(1);
            index += 2;
            continue;
        }

        if (char === '\n') {
            const hard = / {2,}$/.test(buffer);
            buffer = buffer.trimEnd();
            if (hard) {
                push({ type: 'break' });
            } else {
                buffer += ' ';
            }
            index++;
            continue;
        }

        if (char === '`') {
            let end = index;
            while (source[end] === '`') {
                end++;
            }
            const ticks = source.slice(index, end);
            let close = source.indexOf(ticks, end);
            while (close !== -1 && source[close + ticks.length] === '`') {
                while (source[close] === '`') {
                    close++;
                }
                close = source.indexOf(ticks, close);
            }
            if (close !== -1 || (partial && end < source.length)) {
                const code = source.slice(end, close === -1 ? undefined : close).replaceAll('\n', ' ');
                push({ type: 'code', text: /^ .*\S.* $/.test(code) ? code.slice(1, -1) : code });
                index = close === -1 ? source.length : close + ticks.length;
            } else {
                buffer += ticks;
                index = end;
            }
            continue;
        }

        const image = rest === '![';
        if ((char === '[' || image) && depth < MAX_DEPTH) {
            const labelStart = image ? index + 1 : index;
            const labelEnd = closingBracket(source, labelStart, '[', ']');
            if (labelEnd !== -1 && source[labelEnd + 1] === '(') {
                const label = source.slice(labelStart + 1, labelEnd);
                const end = closingBracket(source, labelEnd + 1, '(', ')');
                if (end !== -1 || partial) {
                    const target = source.slice(labelEnd + 2, end === -1 ? undefined : end).trim();
                    const url = (/^<([^>]*)>|^(\S+)/.exec(target) ?? []).slice(1).find(Boolean) ?? '';
                    // Images are never loaded: a remote URL in a reply could carry data out.
                    const href = end === -1 || image ? null : safeHref(url);
                    const children = parseInline(label, false, depth + 1);
                    if (href) {
                        push({ type: 'link', href, children });
                    } else {
                        children.forEach(push);
                    }
                    index = end === -1 ? source.length : end + 1;
                    continue;
                }
            }
        }

        if (char === 'h' || char === '<') {
            const url = /^<?(https?:\/\/[^\s<>]+)>?/.exec(source.slice(index, index + 2048));
            if (url?.[1] && !/\w$/.test(buffer)) {
                const bracketed = char === '<';
                const address = bracketed ? url[1] : url[1].replace(/[.,;:!?'"*_)\]]+$/, '');
                const href = safeHref(address);
                if (href) {
                    push({ type: 'link', href, children: [{ type: 'text', text: address }] });
                    index += bracketed ? url[0].length : address.length;
                    continue;
                }
            }
        }

        const emphasis = EMPHASIS.find(({ marker }) => source.startsWith(marker, index));
        if (emphasis && depth < MAX_DEPTH) {
            const { marker, type } = emphasis;
            const from = index + marker.length;
            const next = source[from] ?? '';
            const opens = next !== '' && !/\s/.test(next) && !(marker.startsWith('_') && /\w$/.test(buffer));
            const close = opens ? closingMarker(source, from, marker) : -1;
            if (close !== -1 || (opens && partial && marker.length === 2)) {
                const inner = source.slice(from, close === -1 ? undefined : close);
                push({ type, children: parseInline(inner, partial && close === -1, depth + 1) });
                index = close === -1 ? source.length : close + marker.length;
                continue;
            }
            buffer += marker;
            index = from;
            continue;
        }

        buffer += char;
        index++;
    }

    if (buffer !== '') {
        nodes.push({ type: 'text', text: buffer });
    }
    return nodes;
}

function splitRow(line: string): string[] {
    const cells: string[] = [];
    let cell = '';
    let inCode = false;
    const source = line.trim().replace(/^\|/, '');

    for (let index = 0; index < source.length; index++) {
        const char = source.charAt(index);
        if (char === '\\' && source[index + 1] === '|') {
            cell += '|';
            index++;
        } else if (char === '|' && !inCode) {
            cells.push(cell.trim());
            cell = '';
        } else {
            if (char === '`') {
                inCode = !inCode;
            }
            cell += char;
        }
    }
    if (cell.trim() !== '') {
        cells.push(cell.trim());
    }
    return cells;
}

function delimiterAlign(line: string | undefined): Align[] | null {
    if (line === undefined || !line.includes('-') || !/[|:]/.test(line)) {
        return null;
    }
    const cells = splitRow(line);
    if (cells.length === 0 || !cells.every((cell) => DELIMITER_CELL.test(cell))) {
        return null;
    }
    return cells.map((cell) => {
        const left = cell.startsWith(':');
        const right = cell.endsWith(':');
        return left && right ? 'center' : right ? 'right' : left ? 'left' : null;
    });
}

function startsBlock(line: string): boolean {
    return FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line) || LIST_ITEM.test(line);
}

function indentOf(line: string): number {
    return line.length - line.trimStart().length;
}

function parseLines(lines: string[], partial: boolean, depth: number): Block[] {
    const blocks: Block[] = [];
    let index = 0;

    while (index < lines.length) {
        const line = lines[index] ?? '';

        if (line.trim() === '') {
            index++;
            continue;
        }

        const fence = FENCE.exec(line);
        if (fence?.[1]) {
            const marker = fence[1];
            const closing = new RegExp(`^ {0,3}\\${marker.charAt(0)}{${marker.length},}\\s*$`);
            const body: string[] = [];
            index++;
            while (index < lines.length && !closing.test(lines[index] ?? '')) {
                body.push(lines[index] ?? '');
                index++;
            }
            index++;
            blocks.push({ type: 'code', language: fence[2] ?? '', text: body.join('\n') });
            continue;
        }

        const heading = HEADING.exec(line);
        if (heading?.[1]) {
            blocks.push({
                type: 'heading',
                level: heading[1].length,
                children: parseInline(heading[2] ?? '', partial && index === lines.length - 1),
            });
            index++;
            continue;
        }

        if (RULE.test(line)) {
            blocks.push({ type: 'rule' });
            index++;
            continue;
        }

        if (QUOTE.test(line) && depth < MAX_DEPTH) {
            const body: string[] = [];
            while (index < lines.length && QUOTE.test(lines[index] ?? '')) {
                body.push(QUOTE.exec(lines[index] ?? '')?.[1] ?? '');
                index++;
            }
            blocks.push({ type: 'quote', children: parseLines(body, partial && index >= lines.length, depth + 1) });
            continue;
        }

        const first = LIST_ITEM.exec(line);
        if (first && depth < MAX_DEPTH) {
            const ordered = /^\d/.test(first[2] ?? '');
            const base = indentOf(line);
            const items: string[][] = [];

            while (index < lines.length) {
                const current = lines[index] ?? '';
                const item = LIST_ITEM.exec(current);
                if (item && indentOf(current) <= base + 1 && !RULE.test(current)) {
                    if (/^\d/.test(item[2] ?? '') !== ordered) {
                        break;
                    }
                    items.push([item[3] ?? '']);
                } else if (current.trim() === '') {
                    const following = lines[index + 1];
                    const continues =
                        following !== undefined &&
                        following.trim() !== '' &&
                        (indentOf(following) > base + 1 || LIST_ITEM.test(following));
                    if (!continues) {
                        break;
                    }
                    items.at(-1)?.push('');
                } else if (indentOf(current) > base + 1) {
                    // Drop only the item's own indentation so nested lists and code keep theirs.
                    const content = base + (first[2]?.length ?? 1) + 1;
                    items.at(-1)?.push(current.slice(Math.min(content, indentOf(current))));
                } else if (!startsBlock(current) && lines[index - 1]?.trim() !== '') {
                    items.at(-1)?.push(current.trim());
                } else {
                    break;
                }
                index++;
            }

            blocks.push({
                type: 'list',
                ordered,
                start: ordered ? Number.parseInt(first[2] ?? '1', 10) : 1,
                items: items.map((item, position) =>
                    parseLines(item, partial && index >= lines.length && position === items.length - 1, depth + 1),
                ),
            });
            continue;
        }

        if (line.includes('|')) {
            const delimiter = lines[index + 1];
            const align = delimiterAlign(delimiter);
            const header = splitRow(line);
            // While streaming, a leading `|` row is treated as a table before its delimiter row is complete.
            const pending =
                partial &&
                line.trimStart().startsWith('|') &&
                index + 2 >= lines.length &&
                /^[\s|:-]*$/.test(delimiter ?? '');

            if ((align && align.length === header.length) || pending) {
                index += 2;
                const rows: Inline[][][] = [];
                while (index < lines.length && (lines[index] ?? '').includes('|')) {
                    const cells = splitRow(lines[index] ?? '');
                    rows.push(header.map((_, column) => parseInline(cells[column] ?? '', partial)));
                    index++;
                }
                blocks.push({
                    type: 'table',
                    align: header.map((_, column) => align?.[column] ?? null),
                    header: header.map((cell) => parseInline(cell, partial)),
                    rows,
                });
                continue;
            }
        }

        const paragraph = [line.trimStart()];
        index++;
        while (index < lines.length) {
            const current = lines[index] ?? '';
            const startsTable = current.includes('|') && delimiterAlign(lines[index + 1]) !== null;
            if (current.trim() === '' || startsBlock(current) || startsTable) {
                break;
            }
            paragraph.push(current.trimStart());
            index++;
        }
        blocks.push({
            type: 'paragraph',
            children: parseInline(paragraph.join('\n').trimEnd(), partial && index >= lines.length),
        });
    }

    return blocks;
}

export function parseMarkdown(source: string, partial = false): Block[] {
    return parseLines(source.replace(/\r\n?/g, '\n').replaceAll('\t', '    ').split('\n'), partial, 0);
}
