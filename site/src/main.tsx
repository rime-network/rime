import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { BrowserRouter, HashRouter, Routes, Route } from 'react-router-dom'
import SiteLayout from './layouts/SiteLayout'
import { routes } from './routes'
import './styles/global.css'

const Router = import.meta.env.VITE_ROUTER === 'hash' ? HashRouter : BrowserRouter

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Router>
      <Routes>
        {routes.map(route => (
          <Route key={route.path} path={route.path} element={<SiteLayout route={route} />} />
        ))}
      </Routes>
    </Router>
  </StrictMode>,
)
