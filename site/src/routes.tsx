import { lazy } from 'react'

export const routes = [
  { path: '/', label: 'Home', title: 'Rime · A quantum-resistant proof-of-work chain', Page: lazy(() => import('./pages/Home')) },
  { path: '/whitepaper', label: 'Whitepaper', title: 'Whitepaper', Page: lazy(() => import('./pages/Whitepaper')) },
  { path: '/mine', label: 'Mine', title: 'Mining', Page: lazy(() => import('./pages/Mine')) },
  { path: '/puzzle', label: 'Puzzles', title: 'Puzzles', Page: lazy(() => import('./pages/Puzzle')) },
  { path: '/play', label: 'Playground', title: 'Playground', Page: lazy(() => import('./pages/Play')) },
  { path: '/roadmap', label: 'Roadmap', title: 'Roadmap', Page: lazy(() => import('./pages/Roadmap')) },
  { path: '*', label: null, title: 'Page not found', Page: lazy(() => import('./pages/NotFound')) },
]

export type SiteRoute = (typeof routes)[number]
