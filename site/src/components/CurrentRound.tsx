import { useEffect, useState } from 'react'
import { getLeaderboard, getStatus, poll, rime, short, type Leaderboard, type NetworkStatus as Status } from '../lib/network'
import NetworkStatus from './NetworkStatus'

const PHASES = {
  closed: 'Round 0 takes no entries; the first puzzle opens at the next round boundary.',
  commit: 'Solvers are committing to hidden tours. Commit before the phase ends.',
  quiet: 'Commitments are closed. Reveals open after the quiet blocks.',
  reveal: 'Committed solvers are revealing their tours. Standings may change until the round settles.',
}

export default function CurrentRound() {
  const [state, setState] = useState<[Status | null, Leaderboard | null] | undefined>(undefined)
  useEffect(() => poll(() => Promise.all([getStatus(), getLeaderboard()]), setState), [])
  const [status, board] = state ?? [null, null]
  const p = status?.puzzle
  return (
    <section>
      <h2>Current round and leaderboard</h2>
      <NetworkStatus />
      {p && (
        <>
          <p>{PHASES[p.phase]}{p.phase !== 'closed' && <>
            {p.baseline !== null && ` ${p.points.toLocaleString('en-US')} points, baseline score ${p.baseline.toLocaleString('en-US')}.`}
            {` Prize pool ${rime(p.pool)}, ${p.commits} commitments, ${p.reveals} valid reveals.`}
          </>}</p>
          {board && board.entries.length > 0 && (
            <div className="table-scroll" tabIndex={0} role="region" aria-label={`Round ${board.round} standings`}>
              <table>
                <thead><tr><th>Place</th><th>Score</th><th>Payout address</th><th>Prize</th></tr></thead>
                <tbody>{board.entries.map(e => (
                  <tr key={e.place}><td>{e.place}</td><td>{e.score.toLocaleString('en-US')}</td><td title={e.payout}>{short(e.payout)}</td><td>{rime(e.prize)}</td></tr>
                ))}</tbody>
              </table>
            </div>
          )}
        </>
      )}
    </section>
  )
}
