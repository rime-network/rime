import PageIntro from '../components/PageIntro'
import ArrowLink from '../components/ArrowLink'
import { overview, milestones } from '../content/roadmap'
import '../styles/guides.css'

export default function Roadmap() {
  return (
    <article className="container document">
      <PageIntro {...overview} />
      <ol className="milestones">
        {milestones.map(item => (
          <li key={item.id}>
            <span className="number">{item.id}</span>
            <h2>{item.title}</h2>
            <span className="state" data-state={item.status}>{item.status}</span>
            <p>{item.detail}</p>
          </li>
        ))}
      </ol>
      <ArrowLink to="/whitepaper#sec-13-3">Read the milestones in the whitepaper</ArrowLink>
    </article>
  )
}
