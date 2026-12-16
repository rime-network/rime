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
          <p>{notice.text} <a href="https://github.com/rime-network/rime/blob/main/docs/known-issues.md">Known issues</a></p>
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
        <h2>Desktop wallet</h2>
        <p>
          Prefer a graphical client? Download <strong>Rime Wallet</strong> for macOS, Windows, or Linux from{' '}
          <a href="https://github.com/rime-network/rime-wallet/releases">rime-wallet Releases</a>. It keeps keys locally in native Rust over IPC, supports 24-word recovery phrases and Vault transfers, and can sync and mine directly inside the app.
        </p>
        <p>
          From the terminal, run <code>rime wallet</code> (or <code>rime dashboard</code>) to open the local loopback wallet and mining console in your browser.
        </p>
        <ArrowLink to="/roadmap">View the roadmap</ArrowLink>
      </section>
    </article>
  )
}
