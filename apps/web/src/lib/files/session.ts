export interface Account {
  name: string;
  roles: string[];
}

export type Session =
  | { mode: 'disabled'; filesEnabled: boolean }
  | { mode: 'development' }
  | { mode: 'cloudflare'; user?: Account }
  | { mode: 'oidc'; user?: undefined; csrf?: undefined }
  | { mode: 'oidc'; user: Account; csrf: string };

function sessionRequest(signal?: AbortSignal, timeout = 12_000): RequestInit {
  return {
    cache: 'no-store',
    credentials: 'same-origin',
    mode: 'same-origin',
    redirect: 'error',
    headers: { 'X-Requested-With': 'XMLHttpRequest' },
    signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(timeout)]) : AbortSignal.timeout(timeout)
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
    if (data.mode === 'cloudflare' || data.mode === 'oidc') {
      const user = 'user' in data ? data.user : undefined;
      if (user == null) return data.mode === 'oidc' ? { mode: 'oidc' } : { mode: 'cloudflare' };
      if (user && typeof user === 'object' && 'name' in user && typeof user.name === 'string'
        && 'roles' in user && Array.isArray(user.roles)
        && user.roles.every((role: unknown) => typeof role === 'string')) {
        const account = { name: user.name, roles: user.roles };
        if (data.mode === 'cloudflare') return { mode: 'cloudflare', user: account };
        if ('csrf_token' in data && typeof data.csrf_token === 'string' && data.csrf_token) {
          return { mode: 'oidc', user: account, csrf: data.csrf_token };
        }
      }
    }
  }
  throw new Error('The server returned an invalid session. Try again.');
}


export async function endSession(csrf: string): Promise<void> {
  const response = await fetch('/auth/logout', {
    ...sessionRequest(),
    method: 'POST',
    headers: { 'X-CSRF-Token': csrf }
  });
  if (!response.ok && response.status !== 401) throw new Error('Could not sign out. Try again.');
}
