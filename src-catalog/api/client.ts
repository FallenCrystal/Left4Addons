export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
  }
}

let sessionToken: string | null = null;
let csrfToken: string | null = null;

export function setSessionToken(token: string | null): void {
  sessionToken = token;
  csrfToken = null;
}

export function setCsrfToken(token: string | null): void {
  csrfToken = token;
}

export async function requestJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  if (init.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  if (sessionToken && !headers.has('Authorization')) {
    headers.set('Authorization', `Bearer ${sessionToken}`);
  }
  if (csrfToken && init.method && !['GET', 'HEAD', 'OPTIONS'].includes(init.method)) {
    headers.set('X-L4A-CSRF', csrfToken);
  }

  const response = await fetch(path, {
    ...init,
    credentials: 'same-origin',
    headers,
  });

  if (!response.ok) {
    let message = `HTTP ${response.status}`;
    try {
      const payload = (await response.json()) as { error?: string };
      if (payload.error) {
        message = payload.error;
      }
    } catch {
      // keep fallback HTTP status
    }
    throw new ApiError(response.status, message);
  }

  return (await response.json()) as T;
}

export function postJson<T>(path: string, body?: unknown, init: RequestInit = {}): Promise<T> {
  return requestJson<T>(path, {
    ...init,
    method: 'POST',
    ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
  });
}

export function patchJson<T>(path: string, body: unknown, init: RequestInit = {}): Promise<T> {
  return requestJson<T>(path, {
    ...init,
    method: 'PATCH',
    body: JSON.stringify(body),
  });
}

export function deleteJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  return requestJson<T>(path, {
    ...init,
    method: 'DELETE',
  });
}
