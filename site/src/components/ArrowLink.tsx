import { Link } from 'react-router-dom'

export default function ArrowLink({ to, children }: { to: string; children: string }) {
  return (
    <Link className="arrow-link" to={to}>
      {children}
      <svg aria-hidden="true" width="18" height="18" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.5">
        <path d="M2 10h15m-6-6 6 6-6 6" />
      </svg>
    </Link>
  )
}
