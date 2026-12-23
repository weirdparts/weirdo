import { Hono } from 'hono'
import { HTTPException } from 'hono/http-exception'
import { bodyLimit } from 'hono/body-limit'
import { openAPIRouteHandler } from 'hono-openapi'
import { Scalar } from '@scalar/hono-api-reference'
import { z } from 'zod'
import { eq } from 'drizzle-orm'
import { assistantRoute } from './assistant'
import { services, authenticated, disconnect, type AppEnv } from './auth'
import { githubRoutes } from './github'
import { preferences } from './schema'
import { colorModes } from '../colorMode'
import { describe, input } from './api'
import { json } from './common'
export { Assistant } from './assistant'

const app = new Hono<AppEnv>()
app.onError((e) =>
  e instanceof HTTPException
    ? json({ error: e.message }, e.status)
    : json({ error: 'Request failed. Check authorization and pull before retrying writes.' }, 502),
)
app.notFound(() => json({ error: 'Not found.' }, 404))
app.all('/mcp', (c) => assistantRoute(c.req.raw, c.env))
app.get('/api/assistant', (c) => assistantRoute(c.req.raw, c.env))
app.use('/api/*', async (c, next) => {
  if (new URL(c.req.url).origin !== c.env.APP_ORIGIN)
    throw new HTTPException(403, { message: 'Unrecognized origin.' })
  if (
    c.req.method !== 'GET' &&
    (c.req.header('Origin') !== c.env.APP_ORIGIN ||
      c.req.header('Content-Type')?.split(';')[0] !== 'application/json')
  )
    throw new HTTPException(403, { message: 'Expected same-origin JSON.' })
  c.header('Cache-Control', 'no-store')
  c.header('Referrer-Policy', 'no-referrer')
  c.header('X-Content-Type-Options', 'nosniff')
  await next()
})
app.use(
  '/api/*',
  bodyLimit({
    maxSize: 4 * 1024 * 1024,
    onError: () => json({ error: 'Request too large.' }, 413),
  }),
)

// Only expose the browser operations the IDE uses. Provider tokens are server-only.
app.post(
  '/api/auth/sign-in/social',
  input(
    z.object({
      provider: z.literal('github'),
      callbackURL: z.string().regex(/^\/w\/[0-9a-f-]{36}#github$/),
    }),
  ),
  async (c) => {
    const { auth } = services(c.env)
    const request = c.req.valid('json')
    return auth.api.signInSocial({
      body: { ...request, errorCallbackURL: request.callbackURL, disableRedirect: true },
      headers: c.req.raw.headers,
      asResponse: true,
    })
  },
)
app.get('/api/auth/callback/github', (c) => services(c.env).auth.handler(c.req.raw))
app.post('/api/auth/sign-out', (c) =>
  services(c.env).auth.api.signOut({ headers: c.req.raw.headers, asResponse: true }),
)

const api = new Hono<AppEnv>()
api.use('*', authenticated)
api.get('/me', describe('Current GitHub identity', z.object({ login: z.string() })), (c) =>
  c.json({ login: c.var.login }),
)
const settings = z
  .object({
    colorMode: z.enum(colorModes),
    font: z.number().int().min(11).max(24),
    binding: z.enum(['b', 'k', 'u', 'y']),
  })
  .strict()
api.get('/preferences', describe('Read saved editor settings', settings.nullable()), async (c) => {
  const row = await c.var.db
    .select()
    .from(preferences)
    .where(eq(preferences.userId, c.var.userId))
    .get()
  return c.json(row ? { colorMode: row.colorMode, font: row.font, binding: row.binding } : null)
})
api.put('/preferences', describe('Save editor settings', settings), input(settings), async (c) => {
  const data = c.req.valid('json')
  await c.var.db
    .insert(preferences)
    .values({ ...data, userId: c.var.userId })
    .onConflictDoUpdate({ target: preferences.userId, set: data })
  return c.json(data)
})
api.post(
  '/github/disconnect',
  describe('Revoke GitHub access and end all IDE sessions', z.object({ revoked: z.boolean() })),
  async (c) => {
    const revoked = await disconnect(c.env, c.var)
    const response = await c.var.auth.api.signOut({ headers: c.req.raw.headers, asResponse: true })
    for (const cookie of response.headers.getSetCookie())
      c.header('Set-Cookie', cookie, { append: true })
    return c.json({ revoked })
  },
)
api.route('/github', githubRoutes)
app.route('/api/v1', api)
app.get(
  '/api/openapi.json',
  openAPIRouteHandler(api, {
    documentation: {
      info: { title: 'Weirdware IDE', version: '1.0.0' },
      servers: [{ url: '/api/v1' }],
      components: {
        securitySchemes: {
          session: { type: 'apiKey', in: 'cookie', name: '__Secure-weirdware.session_token' },
        },
      },
    },
  }),
)
app.get(
  '/api/docs',
  Scalar({
    url: '/api/openapi.json',
    cdn: '/scalar.js',
    withDefaultFonts: false,
    telemetry: false,
  }),
)
export default app
