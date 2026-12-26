import { useSyncExternalStore } from 'react';

import { readDocsToken, subscribeDocsToken, type DocsStoredToken } from './token';

function getServerSnapshot(): DocsStoredToken | null {
    return null;
}

export function useDocsToken(): DocsStoredToken | null {
    return useSyncExternalStore(subscribeDocsToken, readDocsToken, getServerSnapshot);
}
