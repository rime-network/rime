import { useEffect, useState } from 'react'
import { getStatus, poll, rime, type NetworkStatus as Status } from '../lib/network'

const PHASES = { closed: 'closed', commit: 'commit phase', quiet: 'quiet phase', reveal: 'reveal phase' }

/** Live figures from the seed node, refreshed every 30 seconds. */
export default function NetworkStatus() {
  const [status, setStatus] = useState<Status | null | undefined>(undefined)
  useEffect(() => poll(getStatus, setStatus), [])
  if (status === undefined) return <p className="note">Loading live network status…</p>
  if (status === null) return <p className="note">Live network status is unavailable. Check your own node with rime status.</p>
  const p = status.puzzle
  return (
    <dl className="live" aria-live="polite">
      <div><dt>Network</dt><dd>{status.network}</dd></div>
      <div><dt>Height</dt><dd>{status.height.toLocaleString('en-US')}</dd></div>
      <div><dt>Expected hashes, next block</dt><dd>{status.hashesPerBlock.toLocaleString('en-US')}</dd></div>
      <div><dt>Issued</dt><dd>{rime(status.supply)}</dd></div>
      {p && <div><dt>Puzzle</dt><dd>{p.phase === 'closed'
        ? `Round ${p.round + 1} opens at block ${p.phaseEnds.toLocaleString('en-US')}`
        : `Round ${p.round}, ${PHASES[p.phase]} until block ${p.phaseEnds.toLocaleString('en-US')}`}</dd></div>}
    </dl>
  )
}
