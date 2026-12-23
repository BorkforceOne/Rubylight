/** Colours code when the site is built. The colours themselves stand in docs.css: the HTML carries only classes,
 *  because the site's content security policy allows no style attributes. */

import type { ElementContent } from 'hast'
import { bundledLanguages, createCssVariablesTheme, createHighlighter } from 'shiki'

const languages = ['bash', 'diff', 'html', 'http', 'ini', 'java', 'javascript', 'json', 'jsonc', 'kotlin', 'powershell', 'python', 'rust', 'toml', 'typescript', 'xml', 'yaml'] as const
const others: Record<string, (typeof languages)[number]> = { sh: 'bash', shell: 'bash', console: 'bash', ps1: 'powershell', pwsh: 'powershell', yml: 'yaml', js: 'javascript', ts: 'typescript', kt: 'kotlin', py: 'python', rs: 'rust', cfg: 'ini', conf: 'ini', udev: 'ini', desktop: 'ini', svg: 'xml' }

/** The theme's names for the parts of a program, and the classes they get. */
const classes: Record<string, string> = { comment: 'c', keyword: 'k', string: 's', 'string-expression': 's', constant: 'n', function: 'f', parameter: 'v', link: 'l' }

const theme = createCssVariablesTheme({ name: 'classes', variablePrefix: '--', fontStyle: false })
const ready = createHighlighter({ themes: [theme], langs: languages.map((name) => bundledLanguages[name]) })

/** The content of a <code> element: lines of text with coloured spans. A language nobody knows stays plain. */
export async function highlight(code: string, language: string | undefined): Promise<ElementContent[]> {
  const lang = languages.find((name) => name === language) ?? others[language ?? '']
  if (!lang) return [{ type: 'text', value: code }]
  const lines = (await ready).codeToTokensBase(code, { lang, theme })
  const content: ElementContent[] = []
  const write = (text: string) => {
    const last = content.at(-1)
    if (last?.type === 'text') last.value += text
    else content.push({ type: 'text', value: text })
  }
  for (const [i, line] of lines.entries()) {
    if (i) write('\n')
    for (const token of line) {
      const className = classes[/--token-([\w-]+)/.exec(token.color ?? '')?.[1] ?? '']
      if (className && token.content.trim()) content.push({ type: 'element', tagName: 'span', properties: { className: [className] }, children: [{ type: 'text', value: token.content }] })
      else write(token.content)
    }
  }
  return content
}
