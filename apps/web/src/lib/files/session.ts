export interface Account {
  name: string;
  roles: string[];
}

export type Session =
  | { mode: 'disabled'; filesEnabled: boolean }
  | { mode: 'development' }
  | { mode: 'cloudflare'; user?: Account };

function sessionRequest(signal: AbortSignal, timeout = 12_000): RequestInit {
  return {
    cache: 'no-store',
    credentials: 'same-origin',
    mode: 'same-origin',
    redirect: 'error',
    headers: { 'X-Requested-With': 'XMLHttpRequest' },
    signal: AbortSignal.any([signal, AbortSignal.timeout(timeout)])
  };
}

export async function getSession(signal: AbortSignal): Promise<Session> {
  const response = await fetch('/auth/session', sessionRequest(signal));
  if (response.status === 401) return { mode: 'cloudflare' };
  if (!response.ok) throw new Error('Could not check your session. Try again.');
  const data: unknown = await response.json();
  if (data && typeof data === 'object' && 'mode' in data) {
    if (data.mode === 'disabled') return { mode: 'disabled', filesEnabled: 'files_enabled' in data && data.files_enabled === true };
    if (data.mode === 'development') return { mode: 'development' };
    if (data.mode === 'cloudflare') {
      const user = 'user' in data ? data.user : undefined;
      if (user == null) return { mode: 'cloudflare' };
      if (user && typeof user === 'object' && 'name' in user && typeof user.name === 'string'
        && 'roles' in user && Array.isArray(user.roles)
        && user.roles.every((role: unknown) => typeof role === 'string')) {
        return { mode: 'cloudflare', user: { name: user.name, roles: user.roles } };
      }
    }
  }
  throw new Error('The server returned an invalid session. Try again.');
}
