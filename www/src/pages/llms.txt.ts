/** /llms.txt */
import { llms } from '@/docs/llms.ts'
import text from '@/docs/llms.txt?raw'

export const GET = () => new Response(llms(text), { headers: { 'content-type': 'text/plain; charset=utf-8' } })
