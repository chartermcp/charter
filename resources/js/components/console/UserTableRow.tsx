import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';

import type { UserRowDto } from '../../types/console';
import { AvatarBadge } from './AvatarBadge';
import { RoleBadge } from './RoleBadge';
import { StatusPill } from './StatusPill';
import { MoreHorizontalIcon } from './icons';

interface Props {
    user: UserRowDto;
    selected: boolean;
    onToggleSelect: (id: string) => void;
    onEdit: (user: UserRowDto) => void;
    onRevokeTokens: (user: UserRowDto) => void;
    adminRole: string;
}

const useIsomorphicLayoutEffect = typeof window !== 'undefined' ? useLayoutEffect : useEffect;

export function UserTableRow({ user, selected, onToggleSelect, onEdit, onRevokeTokens, adminRole }: Props) {
    const [menuOpen, setMenuOpen] = useState(false);
    const [menuPosition, setMenuPosition] = useState<{ top: number; left: number } | null>(null);
    const buttonRef = useRef<HTMLButtonElement>(null);
    const menuRef = useRef<HTMLDivElement>(null);

    useIsomorphicLayoutEffect(() => {
        if (!menuOpen) {
            setMenuPosition(null);
            return;
        }

        const trigger = buttonRef.current;
        const menu = menuRef.current;
        if (!trigger || !menu) {
            return;
        }

        const rect = trigger.getBoundingClientRect();
        const menuWidth = menu.offsetWidth;
        const menuHeight = menu.offsetHeight;
        const margin = 8;
        const gap = 4;

        const fitsBelow = rect.bottom + gap + menuHeight <= window.innerHeight - margin;
        const top = fitsBelow ? rect.bottom + gap : Math.max(margin, rect.top - gap - menuHeight);
        const left = Math.min(Math.max(margin, rect.right - menuWidth), window.innerWidth - menuWidth - margin);

        setMenuPosition({ top, left });
    }, [menuOpen]);

    useEffect(() => {
        if (!menuOpen) {
            return;
        }

        const handleKeyDown = (event: KeyboardEvent) => {
            if (event.key === 'Escape') {
                setMenuOpen(false);
                buttonRef.current?.focus();
            }
        };

        const handleClose = () => setMenuOpen(false);

        window.addEventListener('keydown', handleKeyDown);
        window.addEventListener('resize', handleClose);
        window.addEventListener('scroll', handleClose, true);

        return () => {
            window.removeEventListener('keydown', handleKeyDown);
            window.removeEventListener('resize', handleClose);
            window.removeEventListener('scroll', handleClose, true);
        };
    }, [menuOpen]);

    return (
        <tr
            className={`group border-b border-line last:border-b-0 transition-colors ${
                selected ? 'bg-surface-subtle' : 'hover:bg-surface-subtle/60'
            }`}
        >
            <td className="w-10 py-3 pl-4 pr-2">
                <input
                    type="checkbox"
                    checked={selected}
                    aria-label={`Select ${user.name}`}
                    onChange={() => onToggleSelect(user.id)}
                    className="size-4 rounded border-line-strong accent-foreground"
                />
            </td>

            <td className="py-3 pr-4">
                <button
                    type="button"
                    onClick={() => onEdit(user)}
                    className="focus-ring flex items-center gap-3 rounded-[8px] text-left"
                >
                    <AvatarBadge name={user.name} size="md" />
                    <div className="min-w-0">
                        <div className="flex items-center gap-2">
                            <span className="truncate text-[13.5px] font-medium text-foreground group-hover:underline">
                                {user.name}
                            </span>
                            {user.status === 'invited' && <StatusPill label="invited" tone="invited" />}
                        </div>
                        <p className="truncate font-mono text-[12px] text-muted">{user.email}</p>
                    </div>
                </button>
            </td>

            <td className="py-3 pr-4">
                <div className="flex flex-wrap items-center gap-1.5">
                    {user.roles.length === 0 ? (
                        <span className="text-[12.5px] text-faint">No roles</span>
                    ) : (
                        user.roles.map((role) => <RoleBadge key={role} role={role} isAdmin={role === adminRole} />)
                    )}
                </div>
            </td>

            <td className="py-3 pr-4 whitespace-nowrap">
                <span className={`font-mono text-[12.5px] ${user.activeTokens === 0 ? 'text-warning' : 'text-soft'}`}>
                    {user.activeTokens} active
                </span>
            </td>

            <td className="py-3 pr-4 whitespace-nowrap text-[12.5px] text-muted">
                {user.provider ? user.provider : 'Password'}
            </td>

            <td className="py-3 pr-4 text-right">
                <button
                    ref={buttonRef}
                    type="button"
                    aria-label={`Actions for ${user.name}`}
                    aria-haspopup="menu"
                    aria-expanded={menuOpen}
                    onClick={() => setMenuOpen((prev) => !prev)}
                    className="focus-ring inline-flex size-7 items-center justify-center rounded-[7px] text-muted transition-colors hover:bg-surface hover:text-foreground"
                >
                    <MoreHorizontalIcon className="size-4" />
                </button>

                {menuOpen &&
                    typeof document !== 'undefined' &&
                    createPortal(
                        <>
                            <div aria-hidden onClick={() => setMenuOpen(false)} className="fixed inset-0 z-30" />
                            <div
                                ref={menuRef}
                                role="menu"
                                style={
                                    menuPosition
                                        ? { top: menuPosition.top, left: menuPosition.left }
                                        : { top: 0, left: 0, visibility: 'hidden' }
                                }
                                className="fixed z-40 w-44 overflow-hidden rounded-[10px] border border-line bg-surface p-1 text-left shadow-[0_12px_32px_rgba(0,0,0,0.16)]"
                            >
                                <button
                                    type="button"
                                    role="menuitem"
                                    onClick={() => {
                                        setMenuOpen(false);
                                        onEdit(user);
                                    }}
                                    className="flex w-full items-center rounded-[7px] px-2.5 py-1.5 text-[13px] text-foreground hover:bg-surface-subtle"
                                >
                                    Edit user &amp; roles
                                </button>
                                <button
                                    type="button"
                                    role="menuitem"
                                    disabled={user.activeTokens === 0}
                                    onClick={() => {
                                        setMenuOpen(false);
                                        onRevokeTokens(user);
                                    }}
                                    className="flex w-full items-center rounded-[7px] px-2.5 py-1.5 text-[13px] text-danger hover:bg-danger/10 disabled:pointer-events-none disabled:opacity-40"
                                >
                                    Revoke all tokens
                                </button>
                            </div>
                        </>,
                        document.body,
                    )}
            </td>
        </tr>
    );
}
