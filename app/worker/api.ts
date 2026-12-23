import { describeRoute, resolver, validator } from 'hono-openapi'
import { z } from 'zod'
import { HTTPException } from 'hono/http-exception'

export const describe = (summary: string, output: z.ZodType) =>
  describeRoute({
    summary,
    security: [{ session: [] }],
    responses: {
      200: {
        description: 'Success',
        content: { 'application/json': { schema: resolver(output) } },
      },
      400: { description: 'Invalid request' },
      401: { description: 'Sign in required' },
      409: { description: 'Review the current account or branch' },
    },
  })
export const input = <T extends z.ZodType>(schema: T) =>
  validator('json', schema, (result) => {
    if (!result.success)
      throw new HTTPException(400, { message: 'Invalid request. Check the fields and file paths.' })
  })
