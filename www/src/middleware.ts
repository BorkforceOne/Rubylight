/** Runs over every page while the site is built. */

import { defineMiddleware } from 'astro:middleware'
import { page } from '@/lib/type.ts'

export const onRequest = defineMiddleware(async (_, next) => {
  const response = await next()
  if (!response.headers.get('content-type')?.startsWith('text/html')) return response
  return new Response(page(await response.text()), response)
})
