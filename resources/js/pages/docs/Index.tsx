import { Link } from '@inertiajs/react';

import { ActionList } from '../../components/docs/ActionList';
import { InlineCode } from '../../components/docs/InlineCode';
import { DocsLayout } from '../../components/docs/DocsLayout';
import { ReadOnlyBadge } from '../../components/docs/ReadOnlyBadge';
import type { DocsIndexProps } from '../../components/docs/types';

const focusRing = 'focus-ring';

export default function Index({ nav, description, sections }: DocsIndexProps) {
    return (
        <DocsLayout title="Overview" nav={nav} active={{ group: 'overview' }}>
            <header className="max-w-[48rem]">
                <h1 className="text-[26px] font-semibold tracking-[-0.3px] text-foreground">Overview</h1>
                <div className="mt-4 space-y-4">
                    {paragraphs(description).map((paragraph, index) => (
                        <p
                            key={`${index}:${paragraph.slice(0, 24)}`}
                            className="text-[15px] leading-7 break-words whitespace-pre-line text-soft"
                        >
                            <InlineCode text={paragraph} />
                        </p>
                    ))}
                </div>
            </header>

            <div className="mt-14 space-y-14">
                {sections.map((section) => (
                    <section key={section.id} className="max-w-[48rem]">
                        <h2 className="text-[17px] font-semibold tracking-[-0.2px] text-foreground">
                            {section.id === 'resources' ? (
                                section.label
                            ) : (
                                <Link
                                    href={section.href}
                                    className={`rounded-sm underline decoration-foreground underline-offset-4 ${focusRing}`}
                                >
                                    {section.label}
                                </Link>
                            )}
                        </h2>
                        <p className="mt-2 text-[15px] leading-7 text-soft">
                            <InlineCode text={section.intro} />
                        </p>

                        {section.actions.length > 0 && (
                            <div className="mt-6">
                                <ActionList actions={section.actions} />
                            </div>
                        )}

                        {section.resources.length > 0 && (
                            <ul className="mt-6 grid gap-3 min-[720px]:grid-cols-2">
                                {section.resources.map((resource) => (
                                    <li key={resource.name}>
                                        <Link
                                            href={resource.href}
                                            className={`flex h-full flex-col rounded-[14px] bg-surface p-4 ${focusRing}`}
                                        >
                                            <span className="flex items-start justify-between gap-3">
                                                <span className="font-medium text-foreground">{resource.label}</span>
                                                {resource.readOnly && <ReadOnlyBadge />}
                                            </span>
                                            {resource.description?.trim() && (
                                                <span className="mt-2 text-sm leading-6 text-muted">
                                                    <InlineCode text={resource.description} />
                                                </span>
                                            )}
                                        </Link>
                                    </li>
                                ))}
                            </ul>
                        )}

                        {section.actions.length === 0 && section.resources.length === 0 && (
                            <p className="mt-4 text-sm text-muted">No resources are enabled.</p>
                        )}
                    </section>
                ))}
            </div>
        </DocsLayout>
    );
}

function paragraphs(text: string): string[] {
    return text
        .replaceAll('\r\n', '\n')
        .split(/\n\s*\n/)
        .map((paragraph) => paragraph.trim())
        .filter((paragraph) => paragraph.length > 0);
}
