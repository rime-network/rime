import source from '../../../docs/whitepaper.md?raw'

// The navigation replaces the manuscript's static list, keeping one TOC.
export const manuscript = source.replace(/^## Contents\s*$[\s\S]*?(?=^## )/m, '')

interface Heading {
  id: string
  title: string
  level: number
  line: number
}

export const headings: Heading[] = []
let inCode = false
manuscript.split('\n').forEach((line, index) => {
  if (/^(```|~~~)/.test(line)) inCode = !inCode
  if (inCode) return
  const match = /^(#{2,3})\s+(.+)$/.exec(line)
  if (!match) return
  const title = match[2].replaceAll('`', '')
  const number = /^\d+(?:\.\d+)*/.exec(title)?.[0]
  const slug = number?.replaceAll('.', '-') ?? 'line-' + (index + 1)
  headings.push({ id: 'sec-' + slug, title, level: match[1].length, line: index + 1 })
})

export const headingAtLine = new Map(headings.map(item => [item.line, item]))
