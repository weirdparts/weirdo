import { betterAuth } from 'better-auth/minimal'
import { drizzleAdapter } from 'better-auth/adapters/drizzle'
import { drizzle } from 'drizzle-orm/d1'
import { and, eq } from 'drizzle-orm'
import { HTTPException } from 'hono/http-exception'
import type { MiddlewareHandler } from 'hono'
import * as schema from './schema'

export function services(env: Env) {
  const db = drizzle(env.DB, { schema })
  const auth = betterAuth({
    appName: 'Weirdware IDE',
    baseURL: env.APP_ORIGIN,
    secret: env.BETTER_AUTH_SECRET,
    // Provider errors may include the callback state or other credentials.
    logger: {
      level: 'error',
      log(level) {
        console.error(JSON.stringify({ event: 'auth_failure', level }))
      },
    },
    database: drizzleAdapter(db, { provider: 'sqlite', schema, transaction: false }),
    session: { expiresIn: 30 * 86400, updateAge: 86400, cookieCache: { enabled: false } },
    account: {
      encryptOAuthTokens: true,
      storeAccountCookie: false,
      accountLinking: { enabled: false },
    },
    socialProviders: {
      github: {
        clientId: env.GITHUB_CLIENT_ID,
        clientSecret: env.GITHUB_CLIENT_SECRET,
        disableDefaultScope: true,
        mapProfileToUser: (profile) => ({ name: profile.login }),
      },
    },
    advanced: { cookiePrefix: 'weirdware', useSecureCookies: env.APP_ORIGIN.startsWith('https:') },
  })
  return { db, auth }
}

export type AppEnv = {
  Bindings: Env
  Variables: ReturnType<typeof services> & { userId: string; login: string; accountId: string }
}
export const authenticated: MiddlewareHandler<AppEnv> = async (c, next) => {
  const { auth, db } = services(c.env)
  const { headers, response } = await auth.api.getSession({
    headers: c.req.raw.headers,
    returnHeaders: true,
  })
  if (!response) throw new HTTPException(401, { message: 'Sign in to GitHub.' })
  const userId = response.user.id
  const github = await db
    .select({ id: schema.account.id })
    .from(schema.account)
    .where(and(eq(schema.account.userId, userId), eq(schema.account.providerId, 'github')))
    .get()
  if (!github) throw new HTTPException(401, { message: 'Reconnect GitHub.' })
  for (const cookie of headers.getSetCookie()) c.header('Set-Cookie', cookie, { append: true })
  c.set('auth', auth)
  c.set('db', db)
  c.set('userId', userId)
  c.set('accountId', github.id)
  c.set('login', response.user.name)
  await next()
}

export async function accessToken({ auth, accountId, userId }: AppEnv['Variables']) {
  try {
    const { accessToken } = await auth.api.getAccessToken({ body: { accountId, userId } })
    if (accessToken) return accessToken
  } catch {
    /* Expired or revoked provider grant. */
  }
  throw new HTTPException(401, { message: 'Reconnect GitHub to continue.' })
}

// The provider credentials are shared by all sessions for an account.
// Disconnect explicitly invalidates every IDE session, even if GitHub is offline.
export async function disconnect(env: Env, vars: AppEnv['Variables']) {
  const { db, userId, accountId } = vars
  let revoked = false
  try {
    const token = await accessToken(vars)
    const r = await fetch(
      'https://api.github.com/applications/' + encodeURIComponent(env.GITHUB_CLIENT_ID) + '/token',
      {
        method: 'DELETE',
        redirect: 'error',
        headers: {
          'User-Agent': 'weirdware-ide',
          'Content-Type': 'application/json',
          Authorization: 'Basic ' + btoa(env.GITHUB_CLIENT_ID + ':' + env.GITHUB_CLIENT_SECRET),
        },
        body: JSON.stringify({ access_token: token }),
      },
    )
    revoked = r.status === 204
  } catch {
    /* Report incomplete provider revocation to the user. */
  }
  await db.batch([
    db.delete(schema.session).where(eq(schema.session.userId, userId)),
    db
      .update(schema.account)
      .set({
        accessToken: null,
        refreshToken: null,
        idToken: null,
        accessTokenExpiresAt: null,
        refreshTokenExpiresAt: null,
      })
      .where(eq(schema.account.id, accountId)),
  ])
  return revoked
}
