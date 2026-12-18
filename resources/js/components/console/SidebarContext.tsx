import { createContext, useContext } from 'react';

interface SidebarContextValue {
    collapsed: boolean;
    toggle: () => void;
    openCommandPalette: () => void;
}

export const SidebarContext = createContext<SidebarContextValue>({
    collapsed: false,
    toggle: () => {},
    openCommandPalette: () => {},
});

export function useConsoleSidebar() {
    return useContext(SidebarContext);
}
