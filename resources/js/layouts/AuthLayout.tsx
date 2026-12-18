import type { ReactNode } from 'react';

import { BrandMark } from '../components/ui';

const SCENIC_PHOTO = '/brand/alpine-lake.jpeg';

interface Props {
    children: ReactNode;
    status?: string | null;
    maxWidthClassName?: string;
}

export function AuthLayout({ children, status, maxWidthClassName = 'max-w-[404px]' }: Props) {
    return (
        <div className="relative isolate flex min-h-svh items-center justify-center px-4 py-12">
            {/* Full-bleed blurred Alpine Lake backdrop with Light lavender / Obsidian dark veil */}
            <div aria-hidden className="pointer-events-none fixed inset-0 -z-10 overflow-hidden">
                <div
                    className="absolute -inset-8 scale-105 bg-cover bg-center blur-[9px]"
                    style={{ backgroundImage: `url('${SCENIC_PHOTO}')` }}
                />
                <div className="absolute inset-0 bg-[#f6f2f9]/55 dark:bg-[#0b0b0e]/72" />
                <div className="absolute inset-0 bg-gradient-to-b from-transparent via-transparent to-[#f6f2f9]/75 dark:to-[#0b0b0e]/85" />
            </div>

            <div className={`w-full ${maxWidthClassName}`}>
                {status && (
                    <p
                        role="status"
                        className="mb-4 rounded-[10px] border border-line bg-surface/90 px-3.5 py-2.5 text-center text-[13.5px] text-soft shadow-sm backdrop-blur-md"
                    >
                        {status}
                    </p>
                )}

                <div className="rounded-[16px] border border-line/90 bg-surface/92 p-7 shadow-[0_24px_60px_rgba(24,18,31,0.16)] backdrop-blur-xl dark:border-[#2a2a35] dark:bg-[#16161b]/92 dark:shadow-[0_24px_72px_rgba(0,0,0,0.68)]">
                    {/* Logo mark + wordmark only (no heading or subtext) */}
                    <div className="mb-6 flex items-center justify-center gap-2.5">
                        <BrandMark className="size-8" />
                        <span className="text-[19px] font-semibold tracking-[-0.025em] text-foreground">Charter</span>
                    </div>

                    {children}
                </div>
            </div>
        </div>
    );
}
