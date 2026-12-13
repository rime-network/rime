import { Link, NavLink } from 'react-router-dom'
import { routes } from '../routes'

export default function Header() {
  return (
    <header className="header">
      <div className="container header-inner">
        <Link className="brand" to="/" aria-label="Rime home">
          <img src={import.meta.env.BASE_URL + 'favicon.svg'} alt="" width="28" height="28" />
          <span>RIME</span>
        </Link>
        <nav aria-label="Main navigation">
          {routes.map(({ path, label }) => label && (
            <NavLink end key={path} to={path}>{label}</NavLink>
          ))}
        </nav>
      </div>
    </header>
  )
}
