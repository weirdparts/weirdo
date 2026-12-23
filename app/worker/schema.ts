import type { ColorMode } from '../colorMode'
import { customType, sqliteTable, integer, text, index, uniqueIndex } from 'drizzle-orm/sqlite-core'

const id = () => text('id').primaryKey()
const timestamp = (name: string) => integer(name, { mode: 'timestamp_ms' })
const audit = () => ({
  createdAt: timestamp('created_at').notNull(),
  updatedAt: timestamp('updated_at').notNull(),
})
export const user = sqliteTable('user', {
  id: id(),
  name: text('name').notNull(),
  email: text('email').notNull().unique(),
  emailVerified: integer('email_verified', { mode: 'boolean' }).notNull(),
  image: text('image'),
  ...audit(),
})
const owner = () =>
  text('user_id')
    .notNull()
    .references(() => user.id, { onDelete: 'cascade' })
export const session = sqliteTable(
  'session',
  {
    id: id(),
    userId: owner(),
    token: text('token').notNull().unique(),
    expiresAt: timestamp('expires_at').notNull(),
    ipAddress: text('ip_address'),
    userAgent: text('user_agent'),
    ...audit(),
  },
  (t) => [index('session_user').on(t.userId)],
)
export const account = sqliteTable(
  'account',
  {
    id: id(),
    userId: owner(),
    accountId: text('account_id').notNull(),
    providerId: text('provider_id').notNull(),
    accessToken: text('access_token'),
    refreshToken: text('refresh_token'),
    idToken: text('id_token'),
    accessTokenExpiresAt: timestamp('access_token_expires_at'),
    refreshTokenExpiresAt: timestamp('refresh_token_expires_at'),
    scope: text('scope'),
    password: text('password'),
    ...audit(),
  },
  (t) => [
    uniqueIndex('provider_subject').on(t.providerId, t.accountId),
    uniqueIndex('user_provider').on(t.userId, t.providerId),
  ],
)
export const verification = sqliteTable(
  'verification',
  {
    id: id(),
    identifier: text('identifier').notNull(),
    value: text('value').notNull(),
    expiresAt: timestamp('expires_at').notNull(),
    ...audit(),
  },
  (t) => [index('verification_identifier').on(t.identifier)],
)
// Keep the original D1 values for saved light (0) and dark (1) preferences.
// Store System separately so syncing never pins another device's appearance.
const colorMode = customType<{ data: ColorMode; driverData: number }>({
  dataType: () => 'integer',
  toDriver: (mode) => (mode === 'system' ? 2 : mode === 'dark' ? 1 : 0),
  fromDriver: (value) => (value === 1 ? 'dark' : value === 0 ? 'light' : 'system'),
})
export const preferences = sqliteTable('preferences', {
  userId: owner().primaryKey(),
  colorMode: colorMode('dark').notNull(),
  font: integer('font').notNull(),
  binding: text('binding').notNull(),
})
