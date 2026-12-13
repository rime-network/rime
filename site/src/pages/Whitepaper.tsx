import { memo, useEffect, useRef, useState } from 'react'
import { Link } from 'react-router-dom'
import Markdown, { type Components, type ExtraProps } from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { headingAtLine, headings, manuscript } from '../content/whitepaper'
import '../styles/paper.css'

function Heading({ children, node }: React.PropsWithChildren<ExtraProps>) {
  const entry = headingAtLine.get(node?.position?.start.line ?? 0)
  const Tag = node?.tagName === 'h2' ? 'h2' : 'h3'
  return (
    <Tag id={entry?.id} tabIndex={-1}>
      {entry ? <Link to={'#' + entry.id}>{children}</Link> : children}
    </Tag>
  )
}

const components: Components = {
  h2: Heading,
  h3: Heading,
  table: ({ children }) => (
    <div className="table-scroll" tabIndex={0} role="region" aria-label="Whitepaper table">
      <table>{children}</table>
    </div>
  ),
  pre: ({ children }) => <pre tabIndex={0}>{children}</pre>,
}

const Manuscript = memo(function Manuscript() {
  return (
    <article className="paper">
      <Markdown remarkPlugins={[remarkGfm]} components={components}>{manuscript}</Markdown>
    </article>
  )
})

function Contents() {
  const [current, setCurrent] = useState('')
  const [open, setOpen] = useState(false)
  const toggle = useRef<HTMLButtonElement>(null)
  const nav = useRef<HTMLElement>(null)

  useEffect(() => {
    const targets = headings.map(entry => document.getElementById(entry.id))
    function update() {
      const visible = targets.findLast(target => target && target.getBoundingClientRect().top <= 180)
      setCurrent(visible?.id ?? '')
    }
    update()
    window.addEventListener('scroll', update, { passive: true })
    return () => window.removeEventListener('scroll', update)
  }, [])

  useEffect(() => {
    const list = nav.current
    const active = list?.querySelector<HTMLElement>('[aria-current]')
    if (!list || !active) return
    if (active.offsetTop < list.scrollTop || active.offsetTop + active.clientHeight > list.scrollTop + list.clientHeight) {
      list.scrollTop = active.offsetTop - list.clientHeight / 3
    }
  }, [current, open])

  return (
    <aside className="contents" onKeyDown={event => {
      if (event.key === 'Escape' && open) {
        setOpen(false)
        toggle.current?.focus()
      }
    }}>
      <span>Contents</span>
      <button ref={toggle} aria-expanded={open} aria-controls="chapters" onClick={() => setOpen(!open)}>
        Contents <span aria-hidden="true">{open ? '−' : '+'}</span>
      </button>
      <nav ref={nav} id="chapters" aria-label="Whitepaper contents" className={open ? 'expanded' : ''}>
        {headings.map(({ id, title, level }) => (
          <Link key={id} to={'#' + id} className={level === 3 ? 'sub' : ''}
            aria-current={current === id ? 'location' : undefined} onClick={() => setOpen(false)}>
            {title}
          </Link>
        ))}
      </nav>
    </aside>
  )
}

export default function Whitepaper() {
  return (
    <div className="container reader">
      <Contents />
      <Manuscript />
    </div>
  )
}
