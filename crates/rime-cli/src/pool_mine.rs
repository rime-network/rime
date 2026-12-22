//! Built-in open-source Stratum CPU miner (`rx/rime` login/job/submit protocol).
//! Connects directly to any compatible Rime mining pool without external closed-source binaries.
use crate::fast;
use crate::http::escape;
use crate::{NET, Res};
use rime_chain::pow::Pow;
use rime_core::address;
use rime_core::hash::H48;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: rime pool-mine --pool <host:port> --address <address> [--pass <worker>] [--threads N] [--fast]

Connects to an rx/rime Stratum pool using open-source RandomX workers (pass --fast for ~6x faster shared 2 GiB dataset mode).";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Job {
    job_id: String,
    blob: Vec<u8>,
    seed_hash: H48,
    target: Vec<u8>,
    height: u64,
    nonce_offset: usize,
    nonce_size: usize,
}

#[derive(Default)]
struct SharedState {
    job: Option<Job>,
    epoch: u64,
}

pub fn run(args: &[&str]) -> Res {
    let mut pool: Option<String> = None;
    let mut addr: Option<String> = None;
    let mut pass = "x".to_string();
    let mut threads = thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let mut fast_mode = false;
    let mut max_shares: Option<u64> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--pool" if i + 1 < args.len() => {
                pool = Some(args[i + 1].to_string());
                i += 2;
            }
            "--address" | "--payout" if i + 1 < args.len() => {
                addr = Some(args[i + 1].to_string());
                i += 2;
            }
            "--pass" if i + 1 < args.len() => {
                pass = args[i + 1].to_string();
                i += 2;
            }
            "--threads" if i + 1 < args.len() => {
                threads = args[i + 1].parse::<usize>().map_err(|_| "bad --threads")?.max(1);
                i += 2;
            }
            "--fast" => {
                fast_mode = true;
                i += 1;
            }
            "--max-shares" if i + 1 < args.len() => {
                max_shares = Some(args[i + 1].parse::<u64>().map_err(|_| "bad --max-shares")?);
                i += 2;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("unknown argument: {other}\n{USAGE}").into()),
        }
    }
    let pool = pool.ok_or_else(|| format!("missing --pool <host:port>\n{USAGE}"))?;
    let addr = addr.ok_or_else(|| format!("missing --address <address>\n{USAGE}"))?;
    let (v, _) = address::decode(NET.hrp, &addr)
        .ok_or_else(|| format!("invalid {} address: {addr}", NET.hrp))?;
    if v != rime_core::tx::POLICY_V0 {
        return Err(format!("unsupported policy version {v}").into());
    }

    let mode = if fast_mode { "fast, shared 2 GiB dataset" } else { "light, pass --fast for ~6x speedup" };
    println!("rime pool-mine ({}) -> {pool} ({threads} thread{}, {mode})", NET.name, if threads == 1 { "" } else { "s" });

    let shared = Arc::new(Mutex::new(SharedState::default()));
    let datasets = fast_mode.then(fast::Datasets::default);
    let stop = Arc::new(AtomicBool::new(false));
    let hashes = Arc::new(AtomicU64::new(0));
    let accepted = Arc::new(AtomicU64::new(0));
    let rejected = Arc::new(AtomicU64::new(0));

    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        match run_session(
            &pool,
            &addr,
            &pass,
            threads,
            max_shares,
            &shared,
            datasets.as_ref(),
            &stop,
            &hashes,
            &accepted,
            &rejected,
        ) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                eprintln!("[pool-mine] disconnected ({e}); reconnecting in 5s...");
                thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_session(
    pool: &str,
    addr: &str,
    pass: &str,
    threads: usize,
    max_shares: Option<u64>,
    shared: &Arc<Mutex<SharedState>>,
    datasets: Option<&fast::Datasets>,
    stop: &Arc<AtomicBool>,
    hashes: &Arc<AtomicU64>,
    accepted: &Arc<AtomicU64>,
    rejected: &Arc<AtomicU64>,
) -> Res {
    let stream = TcpStream::connect(pool)?;
    stream.set_read_timeout(Some(Duration::from_secs(90)))?;
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    let mut reader = BufReader::new(stream);

    let login = format!(
        "{{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"login\",\"params\":{{\"login\":\"{}\",\"pass\":\"{}\",\"agent\":\"rime/{}\"}}}}\n",
        escape(addr),
        escape(pass),
        env!("CARGO_PKG_VERSION"),
    );
    writer.lock().expect("lock").write_all(login.as_bytes())?;

    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err("pool closed connection during login".into());
    }
    if let Some(err) = json_error_message(&line) {
        return Err(format!("pool login rejected: {err}").into());
    }
    let session_id = extract_str_field(&line, "id", true)
        .ok_or("missing session id in pool login response")?;
    let first_job = parse_job(&line).ok_or("missing initial job in pool login response")?;
    println!(
        "[pool-mine] logged in (session {session_id}), job {} height {} target {}",
        first_job.job_id,
        first_job.height,
        hex(&first_job.target)
    );
    {
        let mut s = shared.lock().expect("lock");
        s.job = Some(first_job);
        s.epoch = s.epoch.wrapping_add(1);
    }

    let session_stop = Arc::new(AtomicBool::new(false));
    let next_req_id = Arc::new(AtomicU64::new(10));
    let mut workers = Vec::with_capacity(threads);
    let started = Instant::now();

    for tid in 0..threads {
        let shared = Arc::clone(shared);
        let datasets = datasets.cloned();
        let writer = Arc::clone(&writer);
        let session_stop = Arc::clone(&session_stop);
        let stop = Arc::clone(stop);
        let hashes = Arc::clone(hashes);
        let next_req_id = Arc::clone(&next_req_id);
        let session_id = session_id.clone();

        workers.push(thread::spawn(move || {
            let mut pow = Pow::default();
            let mut fast_vm: Option<(H48, fast::Vm)> = None;
            let mut local_gen = 0u64;
            let mut cur: Option<Job> = None;
            let mut buf: Vec<u8> = Vec::new();
            let mut nonce: u64 = tid as u64;

            while !session_stop.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                let g = {
                    let s = shared.lock().expect("lock");
                    if s.epoch != local_gen {
                        cur = s.job.clone();
                        s.epoch
                    } else {
                        local_gen
                    }
                };
                if g != local_gen {
                    local_gen = g;
                    nonce = tid as u64;
                    if let Some(j) = &cur {
                        buf = j.blob.clone();
                    }
                }
                let Some(job) = cur.as_ref() else {
                    thread::sleep(Duration::from_millis(50));
                    continue;
                };
                if job.nonce_offset + job.nonce_size > buf.len() {
                    thread::sleep(Duration::from_millis(100));
                    continue;
                }
                let nbytes = encode_nonce(nonce, job.nonce_size);
                buf[job.nonce_offset..job.nonce_offset + job.nonce_size].copy_from_slice(&nbytes);
                let hash_res = if let Some(ds) = &datasets {
                    if fast_vm.as_ref().is_none_or(|(k, _)| k != &job.seed_hash) {
                        fast_vm = ds.vm(&job.seed_hash).map(|vm| (job.seed_hash, vm));
                        if fast_vm.is_some() && tid == 0 {
                            println!("[pool-mine] fast-mode 2 GiB RandomX dataset active");
                        }
                    }
                    if let Some((_, vm)) = &fast_vm {
                        Ok(vm.hash(&buf))
                    } else {
                        pow.hash(&job.seed_hash, &buf)
                    }
                } else {
                    pow.hash(&job.seed_hash, &buf)
                };
                match hash_res {
                    Ok(hash) => {
                        hashes.fetch_add(1, Ordering::Relaxed);
                        if share_meets_target(&hash, &job.target) {
                            let req_id = next_req_id.fetch_add(1, Ordering::Relaxed);
                            let submit = format!(
                                "{{\"id\":{req_id},\"jsonrpc\":\"2.0\",\"method\":\"submit\",\"params\":{{\"id\":\"{}\",\"job_id\":\"{}\",\"nonce\":\"{}\",\"result\":\"{}\"}}}}\n",
                                escape(&session_id),
                                escape(&job.job_id),
                                hex(&nbytes),
                                hex(&hash),
                            );
                            if let Ok(mut w) = writer.lock() {
                                let _ = w.write_all(submit.as_bytes());
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("[pool-mine] RandomX error: {e}");
                        thread::sleep(Duration::from_secs(1));
                    }
                }
                nonce = nonce.wrapping_add(threads as u64);
            }
        }));
    }

    let read_res: Res = (|| {
        loop {
            line.clear();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                return Err("EOF from pool".into());
            }
            if line.contains("\"method\":\"job\"") {
                if let Some(job) = parse_job(&line) {
                    let h = hashes.load(Ordering::Relaxed);
                    let rate = h as f64 / started.elapsed().as_secs_f64().max(0.1);
                    println!(
                        "[pool-mine] new job {} height {} target {} ({rate:.1} H/s, accepted={}, rejected={})",
                        job.job_id,
                        job.height,
                        hex(&job.target),
                        accepted.load(Ordering::Relaxed),
                        rejected.load(Ordering::Relaxed),
                    );
                    let mut s = shared.lock().expect("lock");
                    s.job = Some(job);
                    s.epoch = s.epoch.wrapping_add(1);
                }
            } else if line.contains("\"status\":\"OK\"") {
                let acc = accepted.fetch_add(1, Ordering::Relaxed) + 1;
                let h = hashes.load(Ordering::Relaxed);
                let rate = h as f64 / started.elapsed().as_secs_f64().max(0.1);
                println!("[pool-mine] share ACCEPTED (total {acc}, {rate:.1} H/s)");
                if max_shares.is_some_and(|m| acc >= m) {
                    stop.store(true, Ordering::Relaxed);
                    return Ok(());
                }
            } else if let Some(err) = json_error_message(&line) {
                let rej = rejected.fetch_add(1, Ordering::Relaxed) + 1;
                eprintln!("[pool-mine] share REJECTED ({rej}): {err}");
            }
        }
    })();

    session_stop.store(true, Ordering::Relaxed);
    for w in workers {
        let _ = w.join();
    }
    read_res
}

fn encode_nonce(nonce: u64, size: usize) -> Vec<u8> {
    if size == 8 {
        nonce.to_le_bytes().to_vec()
    } else {
        (nonce as u32).to_le_bytes().to_vec()
    }
}

/// Checks whether a 32-byte little-endian RandomX hash satisfies the pool's compact target.
/// Supports standard XMRig 4-byte (u32), 8-byte (u64), and full 32-byte little-endian targets.
fn share_meets_target(hash: &[u8; 32], target: &[u8]) -> bool {
    match target.len() {
        4 => {
            let h = u32::from_le_bytes(hash[28..32].try_into().expect("4 bytes"));
            let t = u32::from_le_bytes(target.try_into().expect("4 bytes"));
            h <= t
        }
        8 => {
            let h = u64::from_le_bytes(hash[24..32].try_into().expect("8 bytes"));
            let t = u64::from_le_bytes(target.try_into().expect("8 bytes"));
            h <= t
        }
        32 => hash.iter().rev().le(target.iter().rev()),
        _ => false,
    }
}

fn parse_job(line: &str) -> Option<Job> {
    let job_id = extract_str_field(line, "job_id", false)?;
    let blob = decode_hex(&extract_str_field(line, "blob", false)?)?;
    let seed_raw = decode_hex(&extract_str_field(line, "seed_hash", false)?)?;
    let seed_hash: H48 = seed_raw.try_into().ok()?;
    let target = decode_hex(&extract_str_field(line, "target", false)?)?;
    let height = extract_u64_field(line, "height").unwrap_or(0);
    let nonce_offset = extract_u64_field(line, "nonce_offset").map_or(68, |v| v as usize);
    let nonce_size = extract_u64_field(line, "nonce_size").map_or(4, |v| v as usize);
    if nonce_size != 4 && nonce_size != 8 {
        return None;
    }
    Some(Job { job_id, blob, seed_hash, target, height, nonce_offset, nonce_size })
}

fn json_error_message(line: &str) -> Option<String> {
    let idx = line.find("\"error\"")?;
    let rest = &line[idx + 7..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    if after.starts_with("null") {
        return None;
    }
    extract_str_field(after, "message", false).or_else(|| Some("pool error".to_string()))
}

fn extract_str_field(haystack: &str, key: &str, in_result: bool) -> Option<String> {
    let scope = if in_result {
        let r = haystack.find("\"result\"")?;
        &haystack[r..]
    } else {
        haystack
    };
    let needle = format!("\"{key}\"");
    let mut start = 0;
    while let Some(pos) = scope[start..].find(&needle) {
        let mut i = start + pos + needle.len();
        let bytes = scope.as_bytes();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b':' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
                let mut out = String::new();
                while i < bytes.len() {
                    match bytes[i] {
                        b'"' => return Some(out),
                        b'\\' if i + 1 < bytes.len() => {
                            out.push(bytes[i + 1] as char);
                            i += 2;
                        }
                        c => {
                            out.push(c as char);
                            i += 1;
                        }
                    }
                }
            }
        }
        start += pos + needle.len();
    }
    None
}

fn extract_u64_field(haystack: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let pos = haystack.find(&needle)?;
    let mut i = pos + needle.len();
    let bytes = haystack.as_bytes();
    while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b':') {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    haystack[start..i].parse().ok()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let hi = nibble(bytes[i])?;
        let lo = nibble(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some(out)
}

fn nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_koboldpool_login_job() {
        let sample = r#"{"error":null,"id":1,"jsonrpc":"2.0","result":{"id":"24","job":{"algo":"rx/rime","blob":"01020304","height":5404,"job_id":"1","nonce_offset":68,"nonce_size":4,"seed_hash":"52dc763600c6a94ca11adb0c0c5235fd85056e7d9ea6b2f9f7caadeadc2b2e806e66323eb7c91336356a1f65c0a869b3","target":"ffffffffffff1f00"},"status":"OK"}}"#;
        assert_eq!(extract_str_field(sample, "id", true).as_deref(), Some("24"));
        let j = parse_job(sample).expect("valid job");
        assert_eq!(j.job_id, "1");
        assert_eq!(j.height, 5404);
        assert_eq!(j.nonce_offset, 68);
        assert_eq!(j.nonce_size, 4);
        assert_eq!(j.target, vec![0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x1f, 0x00]);
    }

    #[test]
    fn share_target_checks_64bit_le() {
        let target = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x1f, 0x00];
        let mut good = [0xffu8; 32];
        good[31] = 0x00;
        good[30] = 0x10;
        assert!(share_meets_target(&good, &target));
        let mut bad = [0u8; 32];
        bad[31] = 0x01;
        assert!(!share_meets_target(&bad, &target));
    }
}
