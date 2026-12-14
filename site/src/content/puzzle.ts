export const overview = {
  label: 'F0 / Manhattan tour',
  title: 'Find a shorter way home.',
  intro: 'Visit 16,384 points exactly once and return to the start, measuring distance along the grid. Each round lasts 180 blocks, and the five best distinct scores share a pool funded by 2% of the block subsidy, initially 180 RIME. Vacant prizes are never minted. Rankings never affect fork choice.',
}

export const timeline = {
  seed: 'For round r, hash the chain ID, round, F0 identifier and 16 consecutive block IDs from rK − 35 through rK − 20. Commits open at rK, where K = 180.',
  stages: [
    ['Commit', '120 blocks', 'rK to rK + 119', 'Commit to the chain ID, round, seed, version byte 0, payout root, salt and solution ID. The wallet pre-signs a reveal locked to the reveal window. The prize address never signs the entry.'],
    ['Quiet', '20 blocks', 'rK + 120 to rK + 139', 'Nodes accept neither commits nor reveals during the gap between submission and disclosure.'],
    ['Reveal', '40 blocks', 'rK + 140 to rK + 179', 'The node automatically submits the saved reveal and retries after restarts or reorganizations during the window. Nodes check the commitment and tour. Unrevealed commits expire.'],
  ],
}

export const scoring = [
  'The shortest closed Manhattan tour wins. To qualify, beat the strip tour. Sort by strip number (x div 512), then by y ascending in even strips and descending in odd strips, then by x and point index.',
  'Each score holds one place. The earliest commit wins it, ordered by block height, transaction index and aux index. Other reveals with that score stay valid but win nothing.',
  'The five places pay 40%, 25%, 15%, 12% and 8% of the pool. Round all five down to whole grain and give first place the rounding remainder. Vacant shares are never minted.',
  'The coinbase at (r + 1)K + 20 settles the round, 200 blocks after it starts. The extra 20 blocks allow shallow reorganizations to resolve.',
]

export const example = {
  title: 'Example · Round 1000',
  intro: 'Section 8.4 of the whitepaper uses 6 points in place of 16,384. Blocks 179,965 through 179,980 supply the seed block IDs. All points lie in strip 0, so sort by y then x. The baseline is 4 + 3 + 7 + 3 + 3 + 10 = 30.',
  points: [[0, 0], [2, 5], [6, 1], [5, 5], [1, 3], [4, 0]],
  tours: [
    { name: 'Baseline', order: [0, 5, 2, 4, 1, 3, 0] },
    { name: 'Alice / Bob', order: [0, 4, 1, 3, 2, 5, 0] },
    { name: 'Dave', order: [0, 2, 5, 3, 1, 4, 0] },
  ],
  sequence: 'Commits run from 180,000 to 180,119, the quiet period from 180,120 to 180,139 and reveals from 180,140 to 180,179. Carol commits at 180,100 but never reveals, so her commitment expires.',
  columns: ['Rank', 'Entrant', 'Commit height / index', 'Reveal height', 'Score', 'Payout (RIME)'],
  results: [
    ['1', 'Alice', '180,010 / 7', '180,141', '22', '72'],
    ['—', 'Bob', '180,055 / 3', '180,150', '22', '0'],
    ['2', 'Dave', '180,118 / 1', '180,160', '26', '45'],
  ],
  outcome: 'Alice committed first and holds score 22. Dave takes second. At height 180,200, the two prizes total 117 RIME. The other 63 RIME remain unminted. The outputs mature after 100 blocks.',
}
