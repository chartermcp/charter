import { Link } from '@inertiajs/react';

import { AssistantChat } from '../../../components/assistant/AssistantChat';
import type { AssistantChatProps } from '../../../components/assistant/types';
import { PageHeader } from '../../../components/console/PageHeader';
import { ConsoleLayout } from '../../../layouts/ConsoleLayout';

export default function AssistantIndex(props: AssistantChatProps) {
    return (
        <ConsoleLayout
            title="Assistant"
            breadcrumbs={[{ label: 'Charter' }, { label: 'Assistant' }]}
            topBarActions={
                <Link
                    href={props.settingsUrl}
                    className="focus-ring inline-flex h-8 items-center rounded-[8px] border border-line bg-surface px-3 text-[13px] font-medium text-foreground transition-colors hover:border-line-strong hover:bg-surface-subtle"
                >
                    Settings
                </Link>
            }
        >
            <PageHeader
                title="Assistant"
                subtitle="Ask questions about resources, fields, and records you can read. Replies stream as they are generated."
            />
            <div className="mt-5">
                <AssistantChat {...props} pageUrl="/console/assistant" />
            </div>
        </ConsoleLayout>
    );
}
