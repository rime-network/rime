import { useEffect, useState } from 'react'
import { getCurrentRound, type PuzzleRound } from '../lib/puzzle'

export default function CurrentRound() {
  const [round, setRound] = useState<PuzzleRound | null>(null)
  useEffect(() => {
    let active = true
    getCurrentRound().then(data => {
      if (active) setRound(data)
    })
    return () => { active = false }
  }, [])

  return (
    <section>
      <h2>Current puzzle and leaderboard</h2>
      {!round ? <p>Available when the testnet launches.</p> : (
        <>
          <h3>Round {round.round} · {round.phase}</h3>
          <p>{round.problem}</p>
          <ol className="standings">
            {round.standings.map(entry => (
              <li value={entry.rank} key={entry.rank}>{entry.payoutRoot} · {entry.score}</li>
            ))}
          </ol>
        </>
      )}
    </section>
  )
}
