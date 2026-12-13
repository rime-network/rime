// View model for the future node RPC. Keep wire-format conversion here.
export interface PuzzleRound {
  round: number
  phase: 'commit' | 'silent' | 'reveal'
  problem: string
  standings: { rank: number; payoutRoot: string; score: string }[]
}

export async function getCurrentRound(): Promise<PuzzleRound | null> {
  return null
}
