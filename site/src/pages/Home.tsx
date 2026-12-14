import { Link } from 'react-router-dom'
import Header from '../components/Header'
import ArrowLink from '../components/ArrowLink'
import Genesis from '../components/Genesis'
import Mark from '../components/Mark'
import NetworkStatus from '../components/NetworkStatus'
import { tagline, principle, mining, machine, status } from '../content/home'
import '../styles/home.css'

function Hero() {
  return (
    <section className="hero" aria-labelledby="rime">
      <Genesis />
      <div className="hero-copy">
        <Mark />
        <h1 id="rime">Rime</h1>
        <p>{tagline}</p>
        <div className="actions">
          <Link className="button primary" to="/whitepaper">
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M12 6C9 4 6 4 2 4.5v15C6 19 9 19 12 21c3-2 6-2 10-1.5v-15C18 4 15 4 12 6Zm0 0v15" />
            </svg>
            Read the whitepaper
          </Link>
          <Link className="button" to="/mine">
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="m4 5 7 7-7 7m9 0h8" />
            </svg>
            Run a node
          </Link>
        </div>
      </div>
    </section>
  )
}

export default function Home() {
  return (
    <>
      <Hero />
      <Header />
      <div className="container chapters">
        <section>
          <span className="eyebrow">{principle.label}</span>
          <div>
            <h2>{principle.title}</h2>
            <p>{principle.text}</p>
            <p>{principle.note}</p>
            <ArrowLink to={principle.to}>{principle.link}</ArrowLink>
          </div>
        </section>
        <section>
          <span className="eyebrow">{mining.label}</span>
          <div>
            <h2>{mining.title}</h2>
            <div className="tracks">
              {mining.tracks.map(track => (
                <div key={track.title}>
                  <h3><span>{track.share}</span> {track.title}</h3>
                  <p>{track.text}</p>
                  <ArrowLink to={track.to}>{track.link}</ArrowLink>
                </div>
              ))}
            </div>
          </div>
        </section>
        <section>
          <span className="eyebrow">{machine.label}</span>
          <div>
            <h2>{machine.title}</h2>
            <p>{machine.text}</p>
            <dl className="sizes">
              {machine.sizes.map(([field, size]) => (
                <div key={field}><dt>{field}</dt><dd>{size}</dd></div>
              ))}
            </dl>
            <ArrowLink to={machine.to}>{machine.link}</ArrowLink>
          </div>
        </section>
        <section>
          <span className="eyebrow">{status.label}</span>
          <div>
            <h2>{status.title}</h2>
            <p>{status.text} The <a href={status.faucet}>faucet</a> sends test coins for your first transaction.</p>
            <NetworkStatus />
            <p>{status.note}</p>
            <ArrowLink to={status.to}>{status.link}</ArrowLink>
          </div>
        </section>
      </div>
    </>
  )
}
