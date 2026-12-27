import type { SVGProps } from 'react';

type IconProps = SVGProps<SVGSVGElement>;

export function DownloadIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M8 2.5v7.5m0 0L5.25 7.25M8 10l2.75-2.75M2.75 11.75v1a1 1 0 0 0 1 1h8.5a1 1 0 0 0 1-1v-1" />
        </svg>
    );
}

export function OverviewIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <rect x="2.25" y="2.25" width="4.75" height="4.75" rx="1.2" />
            <rect x="9" y="2.25" width="4.75" height="4.75" rx="1.2" />
            <rect x="2.25" y="9" width="4.75" height="4.75" rx="1.2" />
            <rect x="9" y="9" width="4.75" height="4.75" rx="1.2" />
        </svg>
    );
}

export function LayersIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M8 1.75 1.75 5 8 8.25 14.25 5 8 1.75Z" />
            <path d="M1.75 8 8 11.25 14.25 8" />
            <path d="M1.75 11 8 14.25 14.25 11" />
        </svg>
    );
}

export function SlidersIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M2.5 4h11M2.5 8h11M2.5 12h11" />
            <circle cx="5.5" cy="4" r="1.5" fill="currentColor" />
            <circle cx="10.5" cy="8" r="1.5" fill="currentColor" />
            <circle cx="6.5" cy="12" r="1.5" fill="currentColor" />
        </svg>
    );
}

export function ShieldIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M8 1.75 2.75 4v3.75c0 3.25 2.25 5.75 5.25 6.5 3-.75 5.25-3.25 5.25-6.5V4L8 1.75Z" />
        </svg>
    );
}

export function UsersIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <circle cx="6" cy="5.25" r="2.25" />
            <path d="M1.75 13.5a4.25 4.25 0 0 1 8.5 0" />
            <circle cx="11.25" cy="5.75" r="1.75" />
            <path d="M11.5 9.75a3.25 3.25 0 0 1 2.75 3.75" />
        </svg>
    );
}

export function KeyIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <circle cx="5.25" cy="8" r="2.75" />
            <path d="M8 8h6.25M11.75 8v2.25M14 8v1.75" />
        </svg>
    );
}

export function ClockListIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <circle cx="8" cy="8" r="6" />
            <path d="M8 4.75V8l2.25 1.5" />
        </svg>
    );
}

export function WebhookIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <circle cx="5" cy="11.25" r="2.15" />
            <circle cx="11.15" cy="11.25" r="2.15" />
            <circle cx="8.1" cy="4.6" r="2.15" />
            <path d="M6.55 6.35 5.7 9.2M9.55 6.4l1.05 2.85M7.15 11.25h1.85" />
        </svg>
    );
}

export function FileCodeIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M4 1.75h5.25L12.75 5.25v9H4a1 1 0 0 1-1-1v-10.5a1 1 0 0 1 1-1Z" />
            <path d="M9.25 1.75V5.25h3.5M6.25 8.5 5 9.75 6.25 11M9.75 8.5 11 9.75 9.75 11" />
        </svg>
    );
}

export function BookOpenIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M2 3.25h4a2 2 0 0 1 2 2v8a1.5 1.5 0 0 0-1.5-1.5H2v-8.5Z" />
            <path d="M14 3.25h-4a2 2 0 0 0-2 2v8a1.5 1.5 0 0 1 1.5-1.5H14v-8.5Z" />
        </svg>
    );
}

export function SearchIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <circle cx="7.25" cy="7.25" r="4.75" />
            <path d="m10.75 10.75 3 3" />
        </svg>
    );
}

export function PanelLeftIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <rect x="2" y="2.5" width="12" height="11" rx="2" />
            <path d="M6 2.5v11" />
        </svg>
    );
}

export function AssistantIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M8 1.75 9.15 5.1 12.5 6.25 9.15 7.4 8 10.75 6.85 7.4 3.5 6.25 6.85 5.1 8 1.75Z" />
            <path d="M12.25 10.25 12.75 11.5 14 12l-1.25.5-.5 1.25-.5-1.25L10.5 12l1.25-.5.5-1.25Z" />
            <path d="M3.5 10.75v3M2 12.25h3" />
        </svg>
    );
}

export function XIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="m4 4 8 8M12 4l-8 8" />
        </svg>
    );
}

export function PlusIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M8 3.25v9.5M3.25 8h9.5" />
        </svg>
    );
}

export function ChevronRightIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="m6 3.5 4.5 4.5L6 12.5" />
        </svg>
    );
}

export function ChevronDownIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="m4 6 4 4 4-4" />
        </svg>
    );
}

export function ExternalLinkIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M6.5 3.5H3.75a1 1 0 0 0-1 1v7.75a1 1 0 0 0 1 1h7.75a1 1 0 0 0 1-1V9.5M9.5 2.75h3.75V6.5M13 3l-5.5 5.5" />
        </svg>
    );
}

export function MoreHorizontalIcon(props: IconProps) {
    return (
        <svg viewBox="0 0 16 16" fill="currentColor" {...props}>
            <circle cx="3.5" cy="8" r="1.25" />
            <circle cx="8" cy="8" r="1.25" />
            <circle cx="12.5" cy="8" r="1.25" />
        </svg>
    );
}

export function CopyIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
            <path d="M10.5 5.5V3.75a1.25 1.25 0 0 0-1.25-1.25h-5.5A1.25 1.25 0 0 0 2.5 3.75v5.5a1.25 1.25 0 0 0 1.25 1.25H5.5" />
        </svg>
    );
}

export function CheckIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.75}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="m3.5 8.5 3 3 6-7" />
        </svg>
    );
}

export function LogOutIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M6.25 2.75H3.75a1 1 0 0 0-1 1v8.5a1 1 0 0 0 1 1h2.5M10.25 11.25 13.5 8l-3.25-3.25M13.5 8H6" />
        </svg>
    );
}

export function AlertTriangleIcon(props: IconProps) {
    return (
        <svg
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            {...props}
        >
            <path d="M8 2.25 1.75 13.25h12.5L8 2.25ZM8 6.25v3.25M8 11.5h.01" />
        </svg>
    );
}
