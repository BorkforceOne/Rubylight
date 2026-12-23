/** The documents' pictures. */
import { media } from '@/docs/serve.ts'

export const { getStaticPaths, GET } = media('webp')
