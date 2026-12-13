import ArrowLink from '../components/ArrowLink'
import CurrentRound from '../components/CurrentRound'
import PageIntro from '../components/PageIntro'
import TourExample from '../components/TourExample'
import { overview, timeline, scoring, example } from '../content/puzzle'
import '../styles/guides.css'

export default function Puzzle() {
  return (
    <article className="container document">
      <PageIntro {...overview} />
      <CurrentRound />
      <section>
        <h2>Three phases of a round</h2>
        <p>{timeline.seed}</p>
        <ol className="stages">
          {timeline.stages.map(([name, length, range, detail]) => (
            <li key={name}>
              <h3>{name} · {length}</h3>
              <span className="note">{range}</span>
              <p>{detail}</p>
            </li>
          ))}
        </ol>
      </section>
      <section>
        <h2>Scoring, ranking and settlement</h2>
        {scoring.map(rule => <p key={rule}>{rule}</p>)}
      </section>
      <section>
        <h2>{example.title}</h2>
        <p>{example.intro}</p>
        <TourExample />
        <p>{example.sequence}</p>
        <div className="table-scroll" tabIndex={0} role="region" aria-label="Example round standings">
          <table>
            <thead><tr>{example.columns.map(name => <th key={name}>{name}</th>)}</tr></thead>
            <tbody>{example.results.map(row => (
              <tr key={row[0]}>{row.map((value, i) => <td key={example.columns[i]}>{value}</td>)}</tr>
            ))}</tbody>
          </table>
        </div>
        <p>{example.outcome}</p>
        <ArrowLink to="/whitepaper#sec-8-4">Read the full example and how reorganizations work</ArrowLink>
      </section>
    </article>
  )
}
