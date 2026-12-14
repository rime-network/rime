// Live testnet data from the seed node's public API. Keep wire-format conversion here.
const API = 'https://faucet.rime.network/api'
const GRAIN = 100_000_000n

export type Phase = 'closed' | 'commit' | 'quiet' | 'reveal'

export interface PuzzleStatus {
  height: number
  round: number
  phase: Phase
  phaseEnds: number
  points: number
  baseline: number | null
  pool: bigint
  commits: number
  reveals: number
}

export interface NetworkStatus {
  network: string
  height: number
  tip: string
  supply: bigint
  hashesPerBlock: bigint
  puzzle: PuzzleStatus | null
}

export interface Standing {
  place: number
  score: number
  payout: string
  prize: bigint
}

export interface Leaderboard {
  round: number
  pool: bigint
  entries: Standing[]
}

/* Large integers arrive as JSON numbers; parse them from the raw text so they keep full precision. */
function bigFields(text: string, names: string[]): string {
  return names.reduce((t, n) => t.replace(new RegExp(`"${n}":(\\d+)`, 'g'), `"${n}":"$1"`), text)
}

async function get(path: string, big: string[]): Promise<any | null> {
  try {
    const res = await fetch(API + path, { signal: AbortSignal.timeout(8000) })
    return res.ok ? JSON.parse(bigFields(await res.text(), big)) : null
  } catch {
    return null
  }
}

export async function getStatus(): Promise<NetworkStatus | null> {
  const s = await get('/status', ['supply', 'next_work', 'pool'])
  if (!s?.running) return null
  const p = s.puzzle
  return {
    network: s.network,
    height: s.height,
    tip: s.tip,
    supply: BigInt(s.supply),
    hashesPerBlock: BigInt(s.next_work),
    puzzle: p && {
      height: p.height, round: p.round, phase: p.phase, phaseEnds: p.phase_ends, points: p.n,
      baseline: p.baseline, pool: BigInt(p.pool), commits: p.commits, reveals: p.reveals,
    },
  }
}

export async function getLeaderboard(): Promise<Leaderboard | null> {
  const l = await get('/leaderboard', ['pool', 'prize'])
  if (!l) return null
  return {
    round: l.round,
    pool: BigInt(l.pool),
    entries: l.entries.map((e: any) => ({ place: e.place, score: e.score, payout: e.payout, prize: BigInt(e.prize) })),
  }
}

/** Formats grains as RIME with up to 8 decimals, trimming trailing zeros. */
export function rime(grains: bigint): string {
  const frac = (grains % GRAIN).toString().padStart(8, '0').replace(/0+$/, '')
  return `${(grains / GRAIN).toLocaleString('en-US')}${frac ? '.' + frac : ''} RIME`
}

/** Shortens an address or hash for display, keeping both ends. */
export function short(s: string, keep = 10): string {
  return s.length > 2 * keep + 1 ? `${s.slice(0, keep)}…${s.slice(-keep)}` : s
}

/** Polls `load` every `ms` while the page is visible. */
export function poll<T>(load: () => Promise<T>, set: (v: T) => void, ms = 30_000): () => void {
  let live = true
  const tick = () => { if (!document.hidden) load().then(v => { if (live) set(v) }) }
  tick()
  const id = setInterval(tick, ms)
  return () => { live = false; clearInterval(id) }
}
