import { ActionList } from '../../components/docs/ActionList';
import { DocsLayout } from '../../components/docs/DocsLayout';
import type { DocsSectionProps } from '../../components/docs/types';

export default function Section({ nav, section, actions }: DocsSectionProps) {
    const group = section.id === 'user' ? 'user' : 'authentication';

    return (
        <DocsLayout nav={nav} active={{ group }}>
            <header className="max-w-[48rem]">
                <h1 className="text-[26px] font-semibold tracking-[-0.3px] text-foreground">{section.label}</h1>
                <p className="mt-3 text-[15px] leading-7 text-soft">{section.intro}</p>
            </header>

            <div className="mt-10 max-w-[48rem]">
                <h2 className="text-[11px] font-medium tracking-[0.16em] text-faint uppercase">Actions</h2>
                <div className="mt-3">
                    <ActionList actions={actions} />
                </div>
            </div>
        </DocsLayout>
    );
}
