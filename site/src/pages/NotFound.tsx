import ArrowLink from '../components/ArrowLink'

export default function NotFound() {
  return (
    <div className="not-found">
      <h1>404</h1>
      <p>Page not found.</p>
      <ArrowLink to="/">Back to home</ArrowLink>
    </div>
  )
}
