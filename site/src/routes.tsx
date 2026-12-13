import { lazy } from 'react'

export const routes = [
  { path: '/', label: 'Home', title: 'Rime (RIME) · Experimental PoW UTXO chain', Page: lazy(() => import('./pages/Home')) },
  { path: '/whitepaper', label: 'Whitepaper', title: 'Technical whitepaper', Page: lazy(() => import('./pages/Whitepaper')) },
  { path: '/mine', label: 'Mine', title: 'Mining and running a node', Page: lazy(() => import('./pages/Mine')) },
  { path: '/puzzle', label: 'Puzzles', title: 'Puzzle track', Page: lazy(() => import('./pages/Puzzle')) },
  { path: '/play', label: 'Playground', title: 'Puzzle playground', Page: lazy(() => import('./pages/Play')) },
  { path: '/roadmap', label: 'Roadmap', title: 'Roadmap and status', Page: lazy(() => import('./pages/Roadmap')) },
  { path: '*', label: null, title: 'Page not found', Page: lazy(() => import('./pages/NotFound')) },
]

export type SiteRoute = (typeof routes)[number]
