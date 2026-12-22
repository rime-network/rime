//! `rime puzzle`: inspect rounds, solve and score instances, and commit with a pre-signed reveal (section 8).
use crate::net::{Msg, PuzzleInfo};
use crate::store::{Store, running_node};
use crate::wallet::{Exposure, Wallet};
use crate::{NET, Res, authorize, coins, load, node, remote_wallet, solver};
use rime_chain::block::SignedTx;
use rime_chain::chain::{COIN, Chain};
use rime_chain::puzzle::Phase;
use rime_core::address;
use rime_core::hash::H48;
use rime_core::puzzle::{Instance, RevealData, encode_solution, normalize, prizes};
use rime_core::tx::{Aux, Input, Output, POLICY_V0, Prevout, Tx};
use rand_core::{OsRng, RngCore};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::time::{Duration, Instant};

pub const USAGE: &str = "puzzle (add --json for machine-readable output):
  rime puzzle status                           show the current round
  rime puzzle instance <out.json> [round]      write a round's points
  rime puzzle solve <instance.json> <out.bin> [seconds]
                                              run the reference solver (default 30 seconds)
  rime puzzle score <instance.json> <solution.bin>
  rime puzzle commit <wallet> <solution.bin> [--standard] [--manual]
                                              commit to a solution; the node reveals it automatically
                                              unless --manual is given
  rime puzzle auto <wallet> [seconds] [--standard] [--watch]
                                              fetch live round, solve in memory, commit, and schedule
                                              reveal in one command (default 15s; --watch loops rounds)
  rime puzzle jobs <wallet>                    list your commits and their status
  rime puzzle reveal <wallet> <job>            submit a reveal now
  rime puzzle leaderboard [round]              show valid reveals and projected prizes
  rime puzzle result <round>                   show the prizes paid at settlement";

/// Coins locked by a commit to pay for its reveal. The remainder returns to the payout address.
const REVEAL_BUDGET: u64 = COIN / 100;

/// Describes round `r` as seen from the chain tip.
pub fn info(chain: &Chain, r: u32) -> PuzzleInfo {
    let rules = chain.params.puzzle;
    let height = chain.tip().height;
    let st = chain.round_state(r);
    let settle = (r + 1) * rules.k + rules.confirm;
    let paid = (r >= 1 && height >= settle).then(|| {
        let cb = chain.block(settle).expect("settled on the main chain").txs.swap_remove(0);
        cb.tx.outputs[1..].iter().map(|o| (o.policy_root, o.value)).collect()
    });
    PuzzleInfo {
        height, round: r, seed: chain.puzzle_seed(r), pool: chain.pool(r),
        commits: st.map_or(0, |s| s.commits.len() as u32),
        ranking: st.map(|s| s.ranking().iter().map(|e| (e.score, e.payout)).collect()).unwrap_or_default(),
        paid,
    }
}

/// Reads round `r` (the next block's round if `None`) from the running node or the local data directory.
fn fetch(r: Option<u32>) -> Res<PuzzleInfo> {
    let height = match running_node() {
        Some(n) => match node::call(n, &Msg::GetStatus)? {
            Msg::Status(s) => s.height,
            m => return Err(format!("unexpected node response: {m:?}").into()),
        },
        None => Store::open(false)?.tree.chain.tip().height,
    };
    let r = r.unwrap_or(NET.puzzle.round(height + 1));
    match running_node() {
        Some(n) => match node::call(n, &Msg::GetPuzzle(r))? {
            Msg::Puzzle(p) => Ok(p),
            m => Err(format!("unexpected node response: {m:?}").into()),
        },
        None => Ok(info(&Store::open(false)?.tree.chain, r)),
    }
}

/// Sends a transaction to the node, or queues it in the local data directory.
fn submit(m: Msg) -> Res {
    if let Some(n) = running_node() {
        return match node::call(n, &m)? {
            Msg::Done(e) if e.is_empty() => Ok(()),
            Msg::Done(e) => Err(e.into()),
            m => Err(format!("unexpected node response: {m:?}").into()),
        };
    }
    let mut s = Store::open(false)?;
    match m {
        Msg::Submit(t) => {
            s.tree.chain.accepts(&s.pending, &t).map_err(|e| format!("invalid transaction: {e:?}"))?;
            s.pending.push(t);
        }
        Msg::Schedule(t) => s.scheduled.push(t),
        _ => unreachable!("only transactions are submitted"),
    }
    s.save()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len().is_multiple_of(2) && s.is_ascii()).then_some(())?;
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Closed => "closed",
        Phase::Commit => "commit",
        Phase::Quiet => "quiet",
        Phase::Reveal => "reveal",
    }
}

fn addr(root: &H48) -> String {
    address::encode(NET.hrp, POLICY_V0, root)
}

/// Reads the round, seed, and point count from an instance file and regenerates the points.
fn read_instance(file: &str) -> Res<(u32, Instance)> {
    let text = fs::read_to_string(file).map_err(|e| format!("failed to read {file}: {e}"))?;
    let field = |name: &str| -> Option<&str> {
        let rest = &text[text.find(&format!("\"{name}\":"))? + name.len() + 3..];
        let rest = rest.trim_start().trim_start_matches('"');
        Some(&rest[..rest.find(['"', ',', '}', '\n'])?])
    };
    let bad = || format!("invalid instance file: {file}");
    let seed: H48 = field("seed").and_then(unhex).and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
    let n: usize = field("n").and_then(|v| v.trim().parse().ok()).filter(|n| (3..=65_536).contains(n)).ok_or_else(bad)?;
    let round = field("round").and_then(|v| v.trim().parse().ok()).ok_or_else(bad)?;
    Ok((round, Instance::generate(&seed, n)))
}

fn read_solution(file: &str, inst: &Instance) -> Res<(Vec<u8>, u64)> {
    let sol = fs::read(file).map_err(|e| format!("failed to read {file}: {e}"))?;
    let score = inst.score(&sol).map_err(|_| "invalid solution: expected a canonical tour, two bytes per point")?;
    Ok((sol, score))
}

struct Job {
    round: u32,
    payout: H48,
    score: u64,
    reveal: SignedTx,
}

fn jobs_file(wallet: &str) -> String {
    format!("{wallet}.jobs")
}

fn read_jobs(wallet: &str) -> Res<Vec<Job>> {
    let text = fs::read_to_string(jobs_file(wallet)).unwrap_or_default();
    text.lines().map(|l| {
        let bad = || format!("corrupt line in {}", jobs_file(wallet));
        let f: Vec<&str> = l.split(' ').collect();
        let [round, payout, score, tx] = f[..] else { return Err(bad().into()) };
        let payout = unhex(payout).and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
        let raw = unhex(tx).ok_or_else(bad)?;
        let reveal = SignedTx::read(&mut &raw[..], false).map_err(|_| bad())?;
        Ok(Job { round: round.parse()?, payout, score: score.parse()?, reveal })
    }).collect()
}

/// The current round as JSON, shared with the dashboard.
pub fn status_json() -> Res<String> {
    let p = fetch(None)?;
    let rules = NET.puzzle;
    let phase = rules.phase(p.height + 1);
    Ok(format!(
        "{{\"height\":{},\"round\":{},\"phase\":\"{}\",\"phase_ends\":{},\"n\":{},\"seed\":{},\"baseline\":{},\"pool\":{},\"commits\":{},\"reveals\":{}}}",
        p.height, p.round, phase_name(phase), phase_end(p.round, phase), rules.n,
        p.seed.map_or("null".into(), |s| format!("\"{}\"", hex(&s))),
        p.seed.map_or("null".into(), |s| Instance::generate(&s, rules.n).baseline().to_string()),
        p.pool, p.commits, p.ranking.len()
    ))
}

fn phase_end(r: u32, phase: Phase) -> u32 {
    let rules = NET.puzzle;
    match phase {
        Phase::Closed => rules.k,
        Phase::Commit => rules.start(r, Phase::Quiet),
        Phase::Quiet => rules.start(r, Phase::Reveal),
        Phase::Reveal => (r + 1) * rules.k,
    }
}

fn status(json: bool) -> Res {
    if json {
        println!("{}", status_json()?);
        return Ok(());
    }
    let p = fetch(None)?;
    let rules = NET.puzzle;
    let phase = rules.phase(p.height + 1);
    let ends = phase_end(p.round, phase);
    let baseline = p.seed.map(|s| Instance::generate(&s, rules.n).baseline());
    println!("round {}, {} phase until height {ends} (tip {})", p.round, phase_name(phase), p.height);
    if let (Some(s), Some(b)) = (p.seed, baseline) {
        println!("{} points, baseline {b}, seed {}", rules.n, hex(&s));
    }
    println!("prize pool {}, commits {}, valid reveals {}", coins(p.pool), p.commits, p.ranking.len());
    Ok(())
}

fn instance(out: &str, round: Option<u32>) -> Res {
    let p = fetch(round)?;
    let seed = p.seed.ok_or("this round has no seed yet")?;
    let inst = Instance::generate(&seed, NET.puzzle.n);
    let mut s = format!(
        "{{\"family\":\"F0\",\"round\":{},\"seed\":\"{}\",\"n\":{},\"baseline\":{},\"points\":[",
        p.round, hex(&seed), inst.points.len(), inst.baseline()
    );
    for (i, (x, y)) in inst.points.iter().enumerate() {
        write!(s, "{}[{x},{y}]", if i > 0 { "," } else { "" })?;
    }
    s.push_str("]}\n");
    fs::write(out, s).map_err(|e| format!("failed to write {out}: {e}"))?;
    println!("wrote round {} with {} points to {out}", p.round, inst.points.len());
    Ok(())
}

fn solve(file: &str, out: &str, seconds: &str, json: bool) -> Res {
    let (_, inst) = read_instance(file)?;
    let secs: u64 = seconds.parse().map_err(|_| "seconds must be a whole number")?;
    let tour = normalize(&solver::solve(&inst, Instant::now() + Duration::from_secs(secs)));
    let sol = encode_solution(&tour);
    fs::write(out, &sol).map_err(|e| format!("failed to write {out}: {e}"))?;
    report(&inst, inst.score(&sol).map_err(|e| format!("solver produced an invalid tour: {e:?}"))?, json)
}

fn score(file: &str, solution: &str, json: bool) -> Res {
    let (_, inst) = read_instance(file)?;
    report(&inst, read_solution(solution, &inst)?.1, json)
}

fn report(inst: &Instance, score: u64, json: bool) -> Res {
    let base = inst.baseline();
    if json {
        println!("{{\"score\":{score},\"baseline\":{base},\"qualifies\":{}}}", score < base);
    } else {
        let pct = 100.0 * (1.0 - score as f64 / base as f64);
        let verdict = if score < base { "qualifies" } else { "does not qualify (must be strictly below the baseline)" };
        println!("score {score}, baseline {base} ({pct:.1}% below), {verdict}");
    }
    Ok(())
}

fn commit(wallet: &str, solution: &str, vault: bool, auto: bool) -> Res {
    let p = fetch(None)?;
    let (rules, next, r) = (NET.puzzle, p.height + 1, p.round);
    if rules.phase(next) != Phase::Commit {
        return Err(format!("round {r} is not accepting commits; the next commit window opens at height {}", (r + 1) * rules.k).into());
    }
    let seed = p.seed.expect("a round in its commit phase has a seed");
    let inst = Instance::generate(&seed, rules.n);
    let (sol, score) = read_solution(solution, &inst)?;
    commit_solution(wallet, r, &seed, &inst, sol, score, vault, auto)
}

#[allow(clippy::too_many_arguments)]
fn commit_solution(
    wallet: &str,
    r: u32,
    seed: &H48,
    inst: &Instance,
    sol: Vec<u8>,
    score: u64,
    vault: bool,
    auto: bool,
) -> Res {
    let rules = NET.puzzle;
    if score >= inst.baseline() {
        return Err(format!("score {score} does not beat the baseline {}", inst.baseline()).into());
    }
    let (seed_bytes, mut exposure) = (load(wallet)?, Exposure::open(wallet)?);
    let w = match running_node() {
        Some(n) => remote_wallet(n, &seed_bytes, vault, &exposure)?,
        None => {
            let s = Store::open(false)?;
            Wallet::local(&seed_bytes, vault, &exposure, &s.tree.chain, &s.pending)
        }
    };
    // The payout address never signs. The fee address signs only the reveal.
    let ((_, payout), (fee_index, fee_acct)) = (w.fresh(0).ok_or("no fresh address")?, w.fresh(1).ok_or("no fresh address")?);
    let (payout, fee_root) = (payout.policy.root(), fee_acct.policy.root());
    let mut salt = [0; 32];
    OsRng.try_fill_bytes(&mut salt)?;
    let data = RevealData { payout_root: payout, salt, solution: sol };
    let cid = NET.chain_id();
    let how = if vault { "vault" } else { "daily" };
    println!("signing with SLH-DSA, a few seconds...");
    let commitment = data.commitment(&cid, r, seed);
    let c = w.build(&mut exposure, &cid, fee_root, REVEAL_BUDGET, how, vec![Aux::Commit { round: r, commitment }])?;

    let input = Input { prev_txid: c.tx.txid(), prev_index: 0, sequence: 0 };
    let aux = vec![Aux::Reveal { round: r, commit_txid: c.tx.txid(), aux_index: 0 }];
    let out = |value| Output { value, policy_version: POLICY_V0, policy_root: payout };
    let mut tx = Tx { inputs: vec![input], outputs: vec![out(0)], aux, lock_height: rules.start(r, Phase::Reveal), fee: 0 };
    let weight = 4 * tx.encode().len() + fee_acct.policy.analyze(&[]).leaves[0].max_witness + data.encode().len();
    tx.fee = weight as u64 * rime_chain::relay::FEE_RATE;
    tx.outputs[0].value = REVEAL_BUDGET - tx.fee;
    let prev = [Prevout { output: c.tx.outputs[0], height: 0 }]; // Height is not signed.
    exposure.record(vault, &[fee_index])?;
    let witness = authorize(fee_acct, how, |lh| tx.sighash(&cid, &prev, lh))?;
    let reveal = SignedTx { tx, witnesses: vec![witness], reveals: vec![data] };

    // Save the job before broadcasting, so the reveal is never lost.
    let mut f = fs::OpenOptions::new().create(true).append(true).open(jobs_file(wallet))?;
    writeln!(f, "{r} {} {score} {}", hex(&payout), hex(&reveal.encode()))?;
    f.sync_data()?;
    submit(Msg::Submit(c))?;
    if auto {
        submit(Msg::Schedule(reveal))?;
    }
    let job = read_jobs(wallet)?.len() - 1;
    println!("committed score {score} to round {r} as job {job}; prizes go to {}", addr(&payout));
    match auto {
        true => println!("the node will reveal at height {}; keep it running until then", rules.start(r, Phase::Reveal)),
        false => println!("reveal between heights {} and {} with: rime puzzle reveal {wallet} {job}", rules.start(r, Phase::Reveal), (r + 1) * rules.k - 1),
    }
    Ok(())
}

fn auto_solve(wallet: &str, secs: u64, vault: bool, watch: bool) -> Res {
    let rules = NET.puzzle;
    let mut last_committed: Option<u32> = None;
    loop {
        let p = fetch(None)?;
        let next = p.height + 1;
        let phase = rules.phase(next);
        if phase != Phase::Commit {
            let next_open = (p.round + 1) * rules.k;
            if !watch {
                return Err(format!(
                    "round {} is in {} phase (tip {}); next commit window opens at height {next_open} (pass --watch to wait)",
                    p.round, phase_name(phase), p.height
                ).into());
            }
            println!("[puzzle auto] round {} in {} phase (tip {}); waiting for commit window at height {next_open}...", p.round, phase_name(phase), p.height);
            std::thread::sleep(Duration::from_secs(30));
            continue;
        }
        if last_committed == Some(p.round) {
            if !watch {
                return Ok(());
            }
            std::thread::sleep(Duration::from_secs(30));
            continue;
        }
        let seed = p.seed.ok_or("active commit round has no seed")?;
        let inst = Instance::generate(&seed, rules.n);
        let base = inst.baseline();
        println!("[puzzle auto] round {} commit window open (pool {}, baseline {base}); solving for {secs}s...", p.round, coins(p.pool));
        let tour = normalize(&solver::solve(&inst, Instant::now() + Duration::from_secs(secs)));
        let sol = encode_solution(&tour);
        let score = inst.score(&sol).map_err(|e| format!("solver produced an invalid tour: {e:?}"))?;
        let pct = 100.0 * (1.0 - score as f64 / base as f64);
        println!("[puzzle auto] solved score {score} ({pct:.2}% below baseline {base})");
        if score >= base {
            if !watch {
                return Err(format!("score {score} did not beat baseline {base}; try more seconds").into());
            }
            std::thread::sleep(Duration::from_secs(15));
            continue;
        }
        commit_solution(wallet, p.round, &seed, &inst, sol, score, vault, true)?;
        last_committed = Some(p.round);
        if !watch {
            return Ok(());
        }
    }
}

fn job_status(j: &Job, p: &PuzzleInfo) -> String {
    let rules = NET.puzzle;
    let (next, open) = (p.height + 1, rules.start(j.round, Phase::Reveal));
    if let Some(paid) = &p.paid {
        return match paid.iter().find(|x| x.0 == j.payout) {
            Some((_, v)) => format!("won {}", coins(*v)),
            None => "settled, no prize".into(),
        };
    }
    if let Some(place) = p.ranking.iter().position(|x| x.1 == j.payout) {
        return format!("revealed, place {}", place + 1);
    }
    match () {
        _ if next < open => format!("waiting for the reveal window at height {open}"),
        _ if next < (j.round + 1) * rules.k => "reveal window open, not revealed yet".into(),
        _ => "not revealed".into(),
    }
}

fn jobs(wallet: &str, json: bool) -> Res {
    let mut rows = vec![];
    for (i, j) in read_jobs(wallet)?.iter().enumerate() {
        rows.push((i, j.round, j.score, job_status(j, &fetch(Some(j.round))?)));
    }
    if json {
        let items: Vec<String> = rows.iter()
            .map(|(i, r, s, st)| format!("{{\"job\":{i},\"round\":{r},\"score\":{s},\"status\":\"{st}\"}}")).collect();
        println!("[{}]", items.join(","));
    } else if rows.is_empty() {
        println!("no puzzle commits for {wallet}");
    } else {
        rows.iter().for_each(|(i, r, s, st)| println!("job {i}: round {r}, score {s}, {st}"));
    }
    Ok(())
}

fn reveal(wallet: &str, job: &str) -> Res {
    let jobs = read_jobs(wallet)?;
    let j = jobs.get(job.parse::<usize>()?).ok_or("no such job")?;
    submit(Msg::Submit(j.reveal.clone()))?;
    println!("submitted the reveal for round {}", j.round);
    Ok(())
}

fn place_prizes(p: &PuzzleInfo) -> Vec<u64> {
    prizes(p.pool, p.ranking.len().min(5))
}

/// A round's ranking as JSON, shared with the faucet's public API.
pub fn leaderboard_json(round: Option<u32>) -> Res<String> {
    let p = fetch(round)?;
    let pz = place_prizes(&p);
    let items: Vec<String> = p.ranking.iter().enumerate()
        .map(|(i, (s, r))| format!("{{\"place\":{},\"score\":{s},\"payout\":\"{}\",\"prize\":{}}}", i + 1, addr(r), pz.get(i).copied().unwrap_or(0)))
        .collect();
    Ok(format!("{{\"round\":{},\"pool\":{},\"entries\":[{}]}}", p.round, p.pool, items.join(",")))
}

fn leaderboard(round: Option<u32>, json: bool) -> Res {
    if json {
        println!("{}", leaderboard_json(round)?);
        return Ok(());
    }
    let p = fetch(round)?;
    let pz = place_prizes(&p);
    let prize = |i: usize| pz.get(i).copied().unwrap_or(0);
    println!("round {}, pool {}, {} valid reveals", p.round, coins(p.pool), p.ranking.len());
    for (i, (s, r)) in p.ranking.iter().enumerate() {
        println!("{:>3}. {s:>12}  {}  {}", i + 1, addr(r), if i < 5 { coins(prize(i)) } else { "-".into() });
    }
    Ok(())
}

fn result(round: &str, json: bool) -> Res {
    let p = fetch(Some(round.parse()?))?;
    let rules = NET.puzzle;
    let Some(paid) = p.paid else {
        return Err(format!("round {} settles at height {}", p.round, (p.round + 1) * rules.k + rules.confirm).into());
    };
    if json {
        let items: Vec<String> = paid.iter().map(|(r, v)| format!("{{\"payout\":\"{}\",\"prize\":{v}}}", addr(r))).collect();
        println!("{{\"round\":{},\"pool\":{},\"paid\":[{}]}}", p.round, p.pool, items.join(","));
    } else if paid.is_empty() {
        println!("round {} settled with no valid reveals; nothing was minted", p.round);
    } else {
        for (i, (r, v)) in paid.iter().enumerate() {
            println!("{}. {}  {}", i + 1, addr(r), coins(*v));
        }
    }
    Ok(())
}

pub fn run(args: &[&str]) -> Res {
    let json = args.contains(&"--json");
    let a: Vec<&str> = args.iter().copied().filter(|x| *x != "--json").collect();
    let round = |s: &str| s.parse::<u32>().map_err(|_| "round must be a number");
    match a[..] {
        ["status"] => status(json),
        ["instance", out] => instance(out, None),
        ["instance", out, r] => instance(out, Some(round(r)?)),
        ["solve", i, out] => solve(i, out, "30", json),
        ["solve", i, out, secs] => solve(i, out, secs, json),
        ["score", i, s] => score(i, s, json),
        ["commit", w, s, ref flags @ ..] if flags.iter().all(|f| ["--standard", "--manual"].contains(f)) => {
            commit(w, s, !flags.contains(&"--standard"), !flags.contains(&"--manual"))
        }
        ["auto", w, ref rest @ ..] => {
            let mut secs = 15u64;
            let mut vault = true;
            let mut watch = false;
            for &arg in rest {
                match arg {
                    "--standard" => vault = false,
                    "--watch" => watch = true,
                    n => secs = n.parse().map_err(|_| "seconds must be a whole number")?,
                }
            }
            auto_solve(w, secs.max(1), vault, watch)
        }
        ["jobs", w] => jobs(w, json),
        ["reveal", w, j] => reveal(w, j),
        ["leaderboard"] => leaderboard(None, json),
        ["leaderboard", r] => leaderboard(Some(round(r)?), json),
        ["result", r] => result(r, json),
        _ => Err(USAGE.into()),
    }
}
