/** A part of the search index, see src/docs/search.ts. */
import { search } from '@/docs/serve.ts'

export const { getStaticPaths, GET } = search('pf_fragment')
