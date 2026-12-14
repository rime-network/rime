import PageIntro from '../components/PageIntro'
import Commands from '../components/Commands'
import ArrowLink from '../components/ArrowLink'
import NetworkStatus from '../components/NetworkStatus'
import { overview, equipment, setup } from '../content/mine'
import { notice } from '../content/shared'
import '../styles/guides.css'

export default function Mine() {
  return (
    <article className="container document">
      <PageIntro {...overview} />
      <section>
        <h2>Network now</h2>
        <NetworkStatus />
      </section>
      <section>
        <h2>Hardware and memory</h2>
        {equipment.map(text => <p key={text}>{text}</p>)}
        <ArrowLink to="/whitepaper#sec-8-2">How the hashpower track works</ArrowLink>
      </section>
      <section>
        <h2>{setup.title}</h2>
        <aside className="notice">
          <h3>{notice.title}</h3>
          <p>{notice.text} <a href="https://github.com/shimotsuki-ren/rime/blob/main/docs/known-issues.md">Known issues</a></p>
        </aside>
        <p>{setup.intro}</p>
        <Commands code={setup.build} />
        <p className="note">{setup.path}</p>
        {setup.terminals.map(step => (
          <div className="step" key={step.title}>
            <h3>{step.title}</h3>
            <p>{step.text}</p>
            <Commands code={step.commands} />
          </div>
        ))}
      </section>
      <section>
        <h2>Mining client</h2>
        <p>Run rime dashboard alongside the node to check its status and pause or resume mining.</p>
        <ArrowLink to="/roadmap">View the roadmap</ArrowLink>
      </section>
    </article>
  )
}
