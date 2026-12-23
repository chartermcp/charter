import { Link } from '@inertiajs/react';
import { memo, type ReactNode } from 'react';

import { CodeWell } from './CodeWell';
import { DataTable, type TableCell } from './DataTable';
import { type Block, type Inline, parseMarkdown, plainText } from './parseMarkdown';

const linkClass =
    'focus-ring rounded-[2px] font-medium text-accent-text underline decoration-accent/40 underline-offset-4';

function renderInline(nodes: Inline[]): ReactNode[] {
    return nodes.map((node, index) => {
        switch (node.type) {
            case 'text':
                return node.text;
            case 'break':
                return <br key={index} />;
            case 'code':
                return (
                    <code
                        key={index}
                        className="rounded-[4px] border border-line bg-surface px-1 py-px font-mono text-[12.5px]"
                    >
                        {node.text}
                    </code>
                );
            case 'strong':
                return (
                    <strong key={index} className="font-semibold">
                        {renderInline(node.children)}
                    </strong>
                );
            case 'em':
                return <em key={index}>{renderInline(node.children)}</em>;
            case 'del':
                return <del key={index}>{renderInline(node.children)}</del>;
            case 'link':
                return node.href.startsWith('/') ? (
                    <Link key={index} href={node.href} className={linkClass}>
                        {renderInline(node.children)}
                    </Link>
                ) : (
                    <a key={index} href={node.href} target="_blank" rel="noopener noreferrer" className={linkClass}>
                        {renderInline(node.children)}
                    </a>
                );
        }
    });
}

function tableCell(nodes: Inline[]): TableCell {
    return { text: plainText(nodes), content: renderInline(nodes) };
}

function renderBlock(block: Block, key: number): ReactNode {
    switch (block.type) {
        case 'paragraph':
            return <p key={key}>{renderInline(block.children)}</p>;
        case 'heading': {
            const Heading = block.level <= 2 ? 'h3' : 'h4';
            return (
                <Heading key={key} className={`font-semibold ${block.level <= 2 ? 'text-[15px]' : 'text-[14px]'}`}>
                    {renderInline(block.children)}
                </Heading>
            );
        }
        case 'code':
            return (
                <CodeWell
                    key={key}
                    text={block.text}
                    label={block.language ? `${block.language} code` : 'Code'}
                    json={/^jsonc?$/i.test(block.language)}
                />
            );
        case 'list': {
            const items = block.items.map((item, index) => (
                <li key={index} className="space-y-1.5 pl-1">
                    {item.map((child, position) =>
                        child.type === 'paragraph' ? (
                            <div key={position}>{renderInline(child.children)}</div>
                        ) : (
                            renderBlock(child, position)
                        ),
                    )}
                </li>
            ));
            return block.ordered ? (
                <ol key={key} start={block.start} className="list-decimal space-y-1 pl-5 marker:text-faint">
                    {items}
                </ol>
            ) : (
                <ul key={key} className="list-disc space-y-1 pl-5 marker:text-faint">
                    {items}
                </ul>
            );
        }
        case 'quote':
            return (
                <blockquote key={key} className="space-y-2 border-l-2 border-line-strong pl-3 text-muted">
                    {block.children.map(renderBlock)}
                </blockquote>
            );
        case 'table':
            return (
                <DataTable
                    key={key}
                    label="Table in the answer"
                    columns={block.header.map((cell, index) => ({
                        label: plainText(cell),
                        align: block.align[index],
                    }))}
                    rows={block.rows.map((row) => row.map(tableCell))}
                />
            );
        case 'rule':
            return <hr key={key} className="border-line" />;
    }
}

interface Props {
    source: string;
    streaming: boolean;
    /** Smaller, softer text for reasoning. */
    quiet?: boolean;
}

export const Markdown = memo(function Markdown({ source, streaming, quiet = false }: Props) {
    return (
        <div
            className={`min-w-0 [overflow-wrap:anywhere] ${
                quiet
                    ? 'space-y-2 text-[13px] leading-5 text-soft'
                    : 'space-y-3 text-[14px] leading-[23px] text-foreground'
            }`}
        >
            {parseMarkdown(source, streaming).map(renderBlock)}
        </div>
    );
});
