import { Suspense, useLayoutEffect } from 'react'
import { Link, useLocation } from 'react-router-dom'
import type { SiteRoute } from '../routes'
import Header from '../components/Header'

// Run after the lazy page has mounted, including on direct links to a section.
function PagePosition() {
  const location = useLocation()
  useLayoutEffect(() => {
    const section = document.getElementById(location.hash.slice(1))
    if (section) {
      section.focus({ preventScroll: true })
      section.scrollIntoView()
    } else {
      window.scrollTo(0, 0)
      document.querySelector('main')?.focus({ preventScroll: true })
    }
  }, [location])
  return null
}

export default function SiteLayout({ route: { Page, path, title } }: { route: SiteRoute }) {
  const home = path === '/'
  useLayoutEffect(() => {
    document.title = home ? title : title + ' · Rime'
  }, [title, home])

  return (
    <>
      <Link className="skip" to="#content">Skip to content</Link>
      {!home && <Header />}
      <main tabIndex={-1} id="content">
        <Suspense fallback={<p className="loading" role="status">Loading…</p>}>
          <Page />
          <PagePosition />
        </Suspense>
      </main>
      <footer className="container footer">
        <span className="motto">Grain by grain.</span>
        <nav aria-label="Project links">
          <a href="https://github.com/shimotsuki-ren/rime">GitHub</a>
          <a href="https://x.com/rime_network">X</a>
          <a href="https://github.com/shimotsuki-ren/rime/blob/main/docs/faq.md">FAQ</a>
          <a href="https://github.com/shimotsuki-ren/rime/blob/main/docs/known-issues.md">Known issues</a>
        </nav>
      </footer>
    </>
  )
}
