// Same-origin session cookie. The browser never handles a GitHub access token.
export class SignInRequired extends Error {}
export async function request<T>(
  path: string,
  body?: object,
  method = body ? 'POST' : 'GET',
): Promise<T> {
  const response = await fetch(path, {
    method,
    headers: body ? { 'Content-Type': 'application/json' } : undefined,
    body: body ? JSON.stringify(body) : undefined,
    cache: 'no-store',
    redirect: 'error',
  })
  if (!response.headers.get('content-type')?.includes('application/json'))
    throw Error('This feature requires the Cloudflare service.')
  const data = await response.json()
  if (response.status === 401)
    throw new SignInRequired(data.message ?? data.error ?? 'Sign in again.')
  if (!response.ok) throw Error(data.message ?? data.error ?? 'Service unavailable')
  return data
}
