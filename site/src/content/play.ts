export const overview = {
  label: 'F0 / Manhattan TSP',
  title: 'Playground',
  intro: 'Visit every point once and return to the start. Each move costs its horizontal and vertical distance combined. Can you beat the strip tour?',
}

export const practice = 'Practice runs in your browser; no wallet or node needed. Testnet rounds derive their points from block hashes.'
export const mobile = 'The playground needs a larger screen. Open this page on a laptop or desktop to practice.'
export const modes = [
  {
    name: 'Hand', min: 12, max: 40, initial: 16,
    help: 'Click points in order or use Tab and Enter. The last point closes the loop automatically. Reset keeps your best tour.',
  },
  {
    name: 'Algorithms', min: 256, max: 2048, initial: 512,
    help: 'Nearest neighbour visits the closest unused point. Then 2-opt swaps two connections whenever reversing the path between them shortens the loop.',
  },
  {
    name: 'Full size', min: 16384, max: 16384, initial: 16384,
    help: 'The browser reference solver runs nearest neighbour, then up to six 2-opt passes looking up to 256 edges ahead. Export the best tour as 32,768 bytes.',
  },
]

export const rules = [
  'The same 48-byte seed and point count always give the same puzzle. SHAKE256 draws distinct points on a 65,536 × 65,536 grid. Everything runs locally without a node, wallet or coins.',
  'The baseline visits vertical strips 512 units wide from left to right, alternating upward and downward. Only a closed tour strictly shorter than the baseline qualifies. Lines show visiting order. Distance follows the grid.',
  'For a canonical solution, start at point 0 and face the direction that puts the smaller of its two neighbours second. Each point index takes two bytes, low byte first. The return to 0 is implicit.',
]
