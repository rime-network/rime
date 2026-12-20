//! `rime wallet` / `rime dashboard`: a local web wallet and node console.
//! It listens on loopback only. API calls require the random token printed at startup, a matching Host
//! header (against DNS rebinding), and, for state changes, a same-origin Origin header (against CSRF).
//! The wallet file path is fixed at startup and never accepted from HTTP requests.
use crate::http::{self, Request, Response, escape};
use crate::net::Msg;
use crate::store::{Store, running_node};
use crate::wallet::{CoinInfo, Exposure, Wallet};
use crate::{NET, Res, addr, keyfile, network_seed, node, parse_amount, remote_status, remote_wallet};
use rand_core::{OsRng, RngCore};
use rime_core::address;
use rime_core::keys::Account;
use rime_core::tx::POLICY_V0;
use std::fs;
use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

pub const USAGE: &str = "usage: rime wallet [wallet-file] [--listen 127.0.0.1:8334] [--no-open]
       rime dashboard [--wallet <file>] [--listen 127.0.0.1:8334] [--no-open]";

const PAGE: &str = include_str!("dashboard.html");

struct Dashboard {
    token: String,
    hosts: Vec<String>,
    wallet_path: String,
    /// Master seed kept in memory while unlocked. Zeroed on lock.
    seed: Mutex<Option<keyfile::Seed>>,
    /// Serializes wallet file writes and transaction signing.
    ops: Mutex<()>,
}

impl Dashboard {
    fn new(listen: SocketAddr, token: String, wallet_path: String) -> Dashboard {
        let port = listen.port();
        let hosts = vec![format!("{listen}"), format!("localhost:{port}")];
        Dashboard { token, hosts, wallet_path, seed: Mutex::new(None), ops: Mutex::new(()) }
    }

    fn authorized(&self, r: &Request) -> bool {
        let given = r.headers.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
        // Compare in constant time.
        given.len() == self.token.len() && given.bytes().zip(self.token.bytes()).fold(0, |a, (x, y)| a | (x ^ y)) == 0
    }

    fn same_origin(&self, r: &Request) -> bool {
        let Some(host) = r.headers.get("host") else { return false };
        r.headers.get("origin").is_some_and(|o| o == &format!("http://{host}"))
    }

    fn handle(&self, r: &Request) -> Response {
        if !r.headers.get("host").is_some_and(|h| self.hosts.contains(h)) {
            return Response::error(403, "unexpected host");
        }
        if r.path == "/" && r.method == "GET" {
            return Response::html(PAGE);
        }
        if !self.authorized(r) {
            return Response::error(403, "missing or wrong token; open the link printed at startup");
        }
        if r.method == "POST" && !self.same_origin(r) {
            return Response::error(403, "cross-origin request refused");
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/api/status") => status(),
            ("POST", "/api/mining") => self.set_mining(r),
            ("GET", "/api/wallet") => self.wallet_summary(),
            ("POST", "/api/wallet/create") => self.wallet_create(r),
            ("POST", "/api/wallet/restore") => self.wallet_restore(r),
            ("POST", "/api/wallet/unlock") => self.wallet_unlock(r),
            ("POST", "/api/wallet/lock") => self.wallet_lock(),
            ("POST", "/api/wallet/preview") => self.wallet_preview(r),
            ("POST", "/api/wallet/send") => self.wallet_send(r),
            ("POST", "/api/wallet/phrase") => self.wallet_phrase(r),
            ("POST", "/api/wallet/passphrase") => self.wallet_passphrase(r),
            _ => Response::error(404, "not found"),
        }
    }

    fn set_mining(&self, r: &Request) -> Response {
        let Some(n) = running_node() else { return Response::error(503, "node is not running") };
        match node::call(n, &Msg::SetMining(r.fields.get("on").is_some_and(|v| v == "1"))) {
            Ok(Msg::Done(e)) if e.is_empty() => status(),
            Ok(Msg::Done(e)) => Response::error(400, &e),
            _ => Response::error(503, "node did not respond"),
        }
    }

    fn display_name(&self) -> String {
        Path::new(&self.wallet_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&self.wallet_path)
            .to_string()
    }

    /// Reads the wallet file if it exists, returning `(text, encrypted)`.
    fn read_wallet_file(&self) -> Res<Option<(String, bool)>> {
        match fs::read_to_string(&self.wallet_path) {
            Ok(t) => {
                let enc = keyfile::is_encrypted(&t);
                Ok(Some((t, enc)))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("failed to read wallet file: {e}").into()),
        }
    }

    /// Ensures unencrypted wallets are loaded into memory and returns `(master_seed, encrypted)`.
    fn unlocked_seed(&self) -> Res<Option<(keyfile::Seed, bool)>> {
        let Some((text, encrypted)) = self.read_wallet_file()? else {
            return Ok(None);
        };
        let mut guard = self.seed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = *guard {
            return Ok(Some((s, encrypted)));
        }
        if encrypted {
            return Ok(None);
        }
        let s = keyfile::decode(&text, || Err("wallet is encrypted".into()))?;
        *guard = Some(s);
        Ok(Some((s, false)))
    }

    fn wallet_summary(&self) -> Response {
        let file_name = escape(&self.display_name());
        let node_addr = running_node();
        let node_running = node_addr.is_some();
        let meta = match self.read_wallet_file() {
            Ok(m) => m,
            Err(e) => return Response::error(500, &e.to_string()),
        };
        let Some((_, encrypted)) = meta else {
            return Response::json(
                200,
                format!(
                    "{{\"state\":\"missing\",\"file\":\"{file_name}\",\"network\":\"{}\",\"hrp\":\"{}\",\"encrypted\":false,\"node_running\":{node_running}}}",
                    NET.name, NET.hrp
                ),
            );
        };
        let seed = match self.unlocked_seed() {
            Ok(Some((s, _))) => s,
            Ok(None) => {
                return Response::json(
                    200,
                    format!(
                        "{{\"state\":\"locked\",\"file\":\"{file_name}\",\"network\":\"{}\",\"hrp\":\"{}\",\"encrypted\":true,\"node_running\":{node_running}}}",
                        NET.name, NET.hrp
                    ),
                );
            }
            Err(e) => return Response::error(500, &e.to_string()),
        };
        let net_seed = network_seed(&seed);
        let exposure = match Exposure::open(&self.wallet_path) {
            Ok(e) => e,
            Err(e) => return Response::error(500, &e.to_string()),
        };
        let (vault_w, std_w, pending) = match scan_both(node_addr, &net_seed, &exposure) {
            Ok(v) => v,
            Err(e) => return Response::error(503, &e.to_string()),
        };
        Response::json(
            200,
            format!(
                "{{\"state\":\"unlocked\",\"file\":\"{file_name}\",\"network\":\"{}\",\"hrp\":\"{}\",\"encrypted\":{encrypted},\"node_running\":{node_running},\"pending\":{pending},\"vault\":{},\"standard\":{}}}",
                NET.name,
                NET.hrp,
                template_json(&vault_w),
                template_json(&std_w)
            ),
        )
    }

    fn ensure_parent_dir(&self) -> Res {
        if let Some(parent) = Path::new(&self.wallet_path).parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        Ok(())
    }

    fn wallet_create(&self, r: &Request) -> Response {
        let _op = self.ops.lock().unwrap_or_else(|e| e.into_inner());
        if Path::new(&self.wallet_path).exists() {
            return Response::error(409, "a wallet file already exists at the configured path");
        }
        let pass = r.fields.get("passphrase").map(String::as_str).unwrap_or("");
        let confirm = r.fields.get("confirm").map(String::as_str).unwrap_or("");
        if pass != confirm {
            return Response::error(400, "the passphrases do not match");
        }
        let mut seed = [0u8; 32];
        if let Err(e) = OsRng.try_fill_bytes(&mut seed) {
            return Response::error(500, &format!("randomness failed: {e}"));
        }
        let pass_opt = (!pass.is_empty()).then_some(pass);
        if let Err(e) = self.ensure_parent_dir()
            .and_then(|()| keyfile::encode(&seed, pass_opt))
            .and_then(|text| keyfile::write(&self.wallet_path, &text, false))
        {
            return Response::error(500, &e.to_string());
        }
        *self.seed.lock().unwrap_or_else(|e| e.into_inner()) = Some(seed);
        let phrase = keyfile::phrase(&seed);
        let address = addr(&Account::derive(&network_seed(&seed), 0, true));
        Response::json(
            200,
            format!(
                "{{\"phrase\":\"{}\",\"address\":\"{}\",\"encrypted\":{}}}",
                escape(&phrase),
                escape(&address),
                pass_opt.is_some()
            ),
        )
    }

    fn wallet_restore(&self, r: &Request) -> Response {
        let _op = self.ops.lock().unwrap_or_else(|e| e.into_inner());
        if Path::new(&self.wallet_path).exists() {
            return Response::error(409, "a wallet file already exists at the configured path");
        }
        let words = r.fields.get("phrase").map(String::as_str).unwrap_or("");
        let seed = match keyfile::from_phrase(words) {
            Ok(s) => s,
            Err(e) => return Response::error(400, &e.to_string()),
        };
        let pass = r.fields.get("passphrase").map(String::as_str).unwrap_or("");
        let confirm = r.fields.get("confirm").map(String::as_str).unwrap_or("");
        if pass != confirm {
            return Response::error(400, "the passphrases do not match");
        }
        let pass_opt = (!pass.is_empty()).then_some(pass);
        if let Err(e) = self.ensure_parent_dir()
            .and_then(|()| keyfile::encode(&seed, pass_opt))
            .and_then(|text| keyfile::write(&self.wallet_path, &text, false))
        {
            return Response::error(500, &e.to_string());
        }
        *self.seed.lock().unwrap_or_else(|e| e.into_inner()) = Some(seed);
        let address = addr(&Account::derive(&network_seed(&seed), 0, true));
        Response::json(
            200,
            format!("{{\"address\":\"{}\",\"encrypted\":{}}}", escape(&address), pass_opt.is_some()),
        )
    }

    fn wallet_unlock(&self, r: &Request) -> Response {
        let _op = self.ops.lock().unwrap_or_else(|e| e.into_inner());
        let text = match fs::read_to_string(&self.wallet_path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Response::error(404, "wallet file not found"),
            Err(e) => return Response::error(500, &format!("failed to read wallet file: {e}")),
        };
        let pass = r.fields.get("passphrase").map(String::as_str).unwrap_or("");
        match keyfile::decode(&text, || Ok(pass.to_string())) {
            Ok(seed) => {
                *self.seed.lock().unwrap_or_else(|e| e.into_inner()) = Some(seed);
                Response::json(200, "{\"unlocked\":true}".into())
            }
            Err(e) => Response::error(401, &e.to_string()),
        }
    }

    fn wallet_lock(&self) -> Response {
        let _op = self.ops.lock().unwrap_or_else(|e| e.into_inner());
        match self.read_wallet_file() {
            Ok(Some((_, true))) => {
                let mut guard = self.seed.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ref mut s) = *guard {
                    s.fill(0);
                }
                *guard = None;
                Response::json(200, "{\"locked\":true}".into())
            }
            Ok(Some((_, false))) => Response::error(400, "set a passphrase before locking this wallet"),
            Ok(None) => Response::error(404, "wallet file not found"),
            Err(e) => Response::error(500, &e.to_string()),
        }
    }

    fn wallet_preview(&self, r: &Request) -> Response {
        let Some((seed, _)) = (match self.unlocked_seed() {
            Ok(v) => v,
            Err(e) => return Response::error(500, &e.to_string()),
        }) else {
            return Response::error(401, "unlock the wallet first");
        };
        let (to_str, root, amount, how) = match parse_transfer(r) {
            Ok(v) => v,
            Err(e) => return Response::error(400, &e),
        };
        let exposure = match Exposure::open(&self.wallet_path) {
            Ok(e) => e,
            Err(e) => return Response::error(500, &e.to_string()),
        };
        let net_seed = network_seed(&seed);
        let vault = how == "vault";
        let w = match scan_one(running_node(), &net_seed, vault, &exposure) {
            Ok(w) => w,
            Err(e) => return Response::error(503, &e.to_string()),
        };
        match w.estimate(root, amount, how) {
            Ok(est) => {
                let total = amount.saturating_add(est.fee);
                Response::json(
                    200,
                    format!(
                        "{{\"to\":\"{}\",\"amount\":{amount},\"fee\":{},\"change\":{},\"total\":{total},\"inputs\":{},\"addresses\":{},\"weight\":{},\"how\":\"{how}\"}}",
                        escape(to_str), est.fee, est.change, est.inputs, est.addresses, est.weight
                    ),
                )
            }
            Err(e) => Response::error(400, &e.to_string()),
        }
    }

    fn wallet_send(&self, r: &Request) -> Response {
        let _op = self.ops.lock().unwrap_or_else(|e| e.into_inner());
        let Some((seed, _)) = (match self.unlocked_seed() {
            Ok(v) => v,
            Err(e) => return Response::error(500, &e.to_string()),
        }) else {
            return Response::error(401, "unlock the wallet first");
        };
        let (_, root, amount, how) = match parse_transfer(r) {
            Ok(v) => v,
            Err(e) => return Response::error(400, &e),
        };
        let mut exposure = match Exposure::open(&self.wallet_path) {
            Ok(e) => e,
            Err(e) => return Response::error(500, &e.to_string()),
        };
        let net_seed = network_seed(&seed);
        let vault = how == "vault";
        if let Some(n) = running_node() {
            let w = match remote_wallet(n, &net_seed, vault, &exposure) {
                Ok(w) => w,
                Err(e) => return Response::error(503, &e.to_string()),
            };
            let tx = match w.pay(&mut exposure, &NET.chain_id(), root, amount, how) {
                Ok(t) => t,
                Err(e) => return Response::error(400, &e.to_string()),
            };
            let (txid, fee, weight) = (hex_h48(&tx.tx.txid()), tx.tx.fee, tx.weight());
            match node::call(n, &Msg::Submit(tx)) {
                Ok(Msg::Done(e)) if e.is_empty() => Response::json(
                    200,
                    format!(
                        "{{\"txid\":\"{txid}\",\"fee\":{fee},\"weight\":{weight},\"amount\":{amount},\"how\":\"{how}\",\"broadcast\":true}}"
                    ),
                ),
                Ok(Msg::Done(e)) => Response::error(400, &e),
                _ => Response::error(503, "node did not respond"),
            }
        } else {
            let mut s = match Store::open(false) {
                Ok(s) => s,
                Err(e) => return Response::error(503, &e.to_string()),
            };
            let w = Wallet::local(&net_seed, vault, &exposure, &s.tree.chain, &s.pending);
            let tx = match w.pay(&mut exposure, &s.tree.chain.chain_id(), root, amount, how) {
                Ok(t) => t,
                Err(e) => return Response::error(400, &e.to_string()),
            };
            if let Err(e) = s.tree.chain.accepts(&s.pending, &tx) {
                return Response::error(400, &format!("invalid transaction: {e:?}"));
            }
            let (txid, fee, weight) = (hex_h48(&tx.tx.txid()), tx.tx.fee, tx.weight());
            s.pending.push(tx);
            if let Err(e) = s.save() {
                return Response::error(500, &e.to_string());
            }
            Response::json(
                200,
                format!(
                    "{{\"txid\":\"{txid}\",\"fee\":{fee},\"weight\":{weight},\"amount\":{amount},\"how\":\"{how}\",\"broadcast\":false}}"
                ),
            )
        }
    }

    fn wallet_phrase(&self, r: &Request) -> Response {
        let Some((text, encrypted)) = (match self.read_wallet_file() {
            Ok(v) => v,
            Err(e) => return Response::error(500, &e.to_string()),
        }) else {
            return Response::error(404, "wallet file not found");
        };
        let seed = if encrypted {
            let pass = r.fields.get("passphrase").map(String::as_str).unwrap_or("");
            match keyfile::decode(&text, || Ok(pass.to_string())) {
                Ok(s) => s,
                Err(e) => return Response::error(401, &e.to_string()),
            }
        } else {
            match self.unlocked_seed() {
                Ok(Some((s, _))) => s,
                Ok(None) => return Response::error(401, "unlock the wallet first"),
                Err(e) => return Response::error(500, &e.to_string()),
            }
        };
        Response::json(200, format!("{{\"phrase\":\"{}\"}}", escape(&keyfile::phrase(&seed))))
    }

    fn wallet_passphrase(&self, r: &Request) -> Response {
        let _op = self.ops.lock().unwrap_or_else(|e| e.into_inner());
        let Some((text, encrypted)) = (match self.read_wallet_file() {
            Ok(v) => v,
            Err(e) => return Response::error(500, &e.to_string()),
        }) else {
            return Response::error(404, "wallet file not found");
        };
        let current = r.fields.get("current").map(String::as_str).unwrap_or("");
        let next = r.fields.get("next").map(String::as_str).unwrap_or("");
        let confirm = r.fields.get("confirm").map(String::as_str).unwrap_or("");
        if next != confirm {
            return Response::error(400, "the new passphrases do not match");
        }
        let seed = if encrypted {
            match keyfile::decode(&text, || Ok(current.to_string())) {
                Ok(s) => s,
                Err(e) => return Response::error(401, &e.to_string()),
            }
        } else {
            match keyfile::decode(&text, || Err("wallet is encrypted".into())) {
                Ok(s) => s,
                Err(e) => return Response::error(500, &e.to_string()),
            }
        };
        let next_opt = (!next.is_empty()).then_some(next);
        if let Err(e) = keyfile::encode(&seed, next_opt).and_then(|encoded| keyfile::write(&self.wallet_path, &encoded, true)) {
            return Response::error(500, &e.to_string());
        }
        *self.seed.lock().unwrap_or_else(|e| e.into_inner()) = Some(seed);
        Response::json(200, format!("{{\"encrypted\":{}}}", next_opt.is_some()))
    }
}

fn parse_transfer(r: &Request) -> Result<(&str, rime_core::hash::H48, u64, &str), String> {
    let to_str = r.fields.get("to").map(|s| s.trim()).unwrap_or("");
    let Some((POLICY_V0, root)) = address::decode(NET.hrp, to_str) else {
        return Err(format!("invalid {} address", NET.name));
    };
    let amount_str = r.fields.get("amount").map(|s| s.trim()).unwrap_or("");
    let amount = parse_amount(amount_str).ok_or_else(|| "invalid amount (up to 8 decimals, > 0)".to_string())?;
    let how = r.fields.get("how").map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or("vault");
    if !matches!(how, "vault" | "daily" | "backup") {
        return Err("spending mode must be vault, daily, or backup".into());
    }
    Ok((to_str, root, amount, how))
}

fn scan_one(node_addr: Option<SocketAddr>, net_seed: &[u8; 32], vault: bool, exposure: &Exposure) -> Res<Wallet> {
    if let Some(n) = node_addr {
        remote_wallet(n, net_seed, vault, exposure)
    } else {
        let s = Store::open(false)?;
        Ok(Wallet::local(net_seed, vault, exposure, &s.tree.chain, &s.pending))
    }
}

fn scan_both(node_addr: Option<SocketAddr>, net_seed: &[u8; 32], exposure: &Exposure) -> Res<(Wallet, Wallet, usize)> {
    if let Some(n) = node_addr {
        let v = remote_wallet(n, net_seed, true, exposure)?;
        let s = remote_wallet(n, net_seed, false, exposure)?;
        let pending = remote_status(n)?.pending as usize;
        Ok((v, s, pending))
    } else {
        let st = Store::open(false)?;
        let v = Wallet::local(net_seed, true, exposure, &st.tree.chain, &st.pending);
        let s = Wallet::local(net_seed, false, exposure, &st.tree.chain, &st.pending);
        Ok((v, s, st.pending.len()))
    }
}

fn hex_h48(id: &rime_core::hash::H48) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn template_json(w: &Wallet) -> String {
    let (available, immature) = w.balance();
    let receive_index = w.receive_index();
    let receive_address = addr(w.receive());
    let (fresh_index, fresh_address) = match w.fresh(0) {
        Some((i, a)) => (i, addr(a)),
        None => (receive_index, receive_address.clone()),
    };
    let utxos: Vec<String> = w.utxos().into_iter().map(coin_json).collect();
    format!(
        "{{\"available\":{available},\"immature\":{immature},\"receive_index\":{receive_index},\"receive_address\":\"{}\",\"fresh_index\":{fresh_index},\"fresh_address\":\"{}\",\"utxos\":[{}]}}",
        escape(&receive_address),
        escape(&fresh_address),
        utxos.join(",")
    )
}

fn coin_json(c: CoinInfo) -> String {
    let txid = hex_h48(&c.outpoint.0);
    format!(
        "{{\"txid\":\"{txid}\",\"vout\":{},\"value\":{},\"height\":{},\"index\":{},\"exposed\":{}}}",
        c.outpoint.1, c.value, c.height, c.index, c.exposed
    )
}

/// Node and puzzle status as JSON; also served publicly by the faucet.
pub fn status() -> Response {
    let Some(n) = running_node() else { return Response::json(200, "{\"running\":false}".into()) };
    let (Ok(Msg::Status(s)), Ok(p)) = (node::call(n, &Msg::GetStatus), crate::puzzle::status_json()) else {
        return Response::error(503, "node did not respond");
    };
    let mining = match s.mining {
        crate::net::Mining::Off => "off",
        crate::net::Mining::Paused => "paused",
        crate::net::Mining::On => "on",
    };
    let tip = hex_h48(&s.tip);
    Response::json(
        200,
        format!(
            "{{\"running\":true,\"network\":\"{}\",\"height\":{},\"tip\":\"{tip}\",\"peers\":{},\"pending\":{},\"supply\":{},\"next_work\":{},\"mining\":\"{mining}\",\"hashes\":{},\"puzzle\":{p}}}",
            NET.name, s.height, s.peers, s.pending, s.supply, s.next_work, s.hashes
        ),
    )
}

pub fn run(args: &[&str]) -> Res {
    let mut listen: SocketAddr = "127.0.0.1:8334".parse()?;
    let mut wallet_path: Option<String> = None;
    let mut open = true;
    let mut it = args.iter();
    while let Some(&arg) = it.next() {
        match arg {
            "--listen" => {
                let a = *it.next().ok_or(USAGE)?;
                listen = a.parse().map_err(|_| "invalid listen address")?;
            }
            "--wallet" => {
                let w = *it.next().ok_or(USAGE)?;
                wallet_path = Some(w.to_string());
            }
            "--no-open" => open = false,
            other if !other.starts_with('-') && wallet_path.is_none() => {
                wallet_path = Some(other.to_string());
            }
            _ => return Err(USAGE.into()),
        }
    }
    if !listen.ip().is_loopback() {
        return Err("the local wallet controls your keys and node, so it listens on loopback only".into());
    }
    let wallet_path = wallet_path.unwrap_or_else(|| crate::store::dir().join("wallet").to_string_lossy().into_owned());
    let listener = TcpListener::bind(listen).map_err(|e| format!("failed to listen on {listen}: {e}"))?;
    let bound = listener.local_addr().unwrap_or(listen);
    let mut t = [0u8; 24];
    OsRng.try_fill_bytes(&mut t)?;
    let token: String = t.iter().map(|b| format!("{b:02x}")).collect();
    let d = Dashboard::new(bound, token, wallet_path.clone());
    let url = format!("http://{bound}/#{}", d.token);
    println!("wallet & dashboard: {url}\nwallet file: {wallet_path}\nthe link contains an access token; do not share it");
    if open {
        open_browser(&url);
    }
    http::serve_listener(listener, move |r| d.handle(r))
}

/// Best-effort launch of the system default browser on macOS, Windows, and desktop Linux.
fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return;
        }
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    #[cfg(any(target_os = "macos", target_os = "windows", unix))]
    {
        let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::net::IpAddr;

    fn req(method: &str, path: &str, token: &str, fields: &[(&str, &str)]) -> Request {
        let mut headers = HashMap::new();
        headers.insert("host".into(), "127.0.0.1:8334".into());
        if !token.is_empty() {
            headers.insert("authorization".into(), format!("Bearer {token}"));
        }
        if method == "POST" {
            headers.insert("origin".into(), "http://127.0.0.1:8334".into());
        }
        let fields = fields.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
        Request {
            method: method.into(),
            path: path.into(),
            fields,
            headers,
            body: vec![],
            peer: "127.0.0.1".parse::<IpAddr>().unwrap(),
        }
    }

    fn temp_wallet(tag: &str) -> String {
        let dir = std::env::temp_dir().join(format!("rime-wallet-ui-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("wallet").to_string_lossy().into_owned()
    }

    #[test]
    fn rejects_bad_host_token_and_origin() {
        let path = temp_wallet("auth");
        let d = Dashboard::new("127.0.0.1:8334".parse().unwrap(), "secret".into(), path);

        let mut bad_host = req("GET", "/api/wallet", "secret", &[]);
        bad_host.headers.insert("host".into(), "evil.example:8334".into());
        assert_eq!(d.handle(&bad_host).status, 403);

        let bad_tok = req("GET", "/api/wallet", "wrong", &[]);
        assert_eq!(d.handle(&bad_tok).status, 403);

        let mut bad_origin = req("POST", "/api/wallet/create", "secret", &[]);
        bad_origin.headers.insert("origin".into(), "http://evil.example".into());
        assert_eq!(d.handle(&bad_origin).status, 403);

        let _ = fs::remove_dir_all(Path::new(&d.wallet_path).parent().unwrap());
    }

    #[test]
    fn create_lock_unlock_phrase_and_passphrase_lifecycle() {
        let path = temp_wallet("lifecycle");
        let d = Dashboard::new("127.0.0.1:8334".parse().unwrap(), "tok".into(), path.clone());

        // Missing before creation.
        let r = d.handle(&req("GET", "/api/wallet", "tok", &[]));
        assert_eq!(r.status, 200);
        let body = String::from_utf8(r.body).unwrap();
        assert!(body.contains("\"state\":\"missing\""));

        // Create encrypted wallet.
        let r = d.handle(&req("POST", "/api/wallet/create", "tok", &[("passphrase", "frost-pass"), ("confirm", "frost-pass")]));
        assert_eq!(r.status, 200);
        let body = String::from_utf8(r.body).unwrap();
        assert!(body.contains("\"encrypted\":true"));
        assert!(body.contains("\"phrase\":\""));

        // Creating again must be refused.
        let r = d.handle(&req("POST", "/api/wallet/create", "tok", &[("passphrase", "a"), ("confirm", "a")]));
        assert_eq!(r.status, 409);

        // Lock clears memory seed.
        let r = d.handle(&req("POST", "/api/wallet/lock", "tok", &[]));
        assert_eq!(r.status, 200);
        let r = d.handle(&req("GET", "/api/wallet", "tok", &[]));
        assert!(String::from_utf8(r.body).unwrap().contains("\"state\":\"locked\""));

        // Phrase requires correct passphrase.
        assert_eq!(d.handle(&req("POST", "/api/wallet/phrase", "tok", &[("passphrase", "wrong")])).status, 401);
        assert_eq!(d.handle(&req("POST", "/api/wallet/phrase", "tok", &[("passphrase", "frost-pass")])).status, 200);

        // Unlock with wrong passphrase fails, right passphrase succeeds.
        assert_eq!(d.handle(&req("POST", "/api/wallet/unlock", "tok", &[("passphrase", "wrong")])).status, 401);
        assert_eq!(d.handle(&req("POST", "/api/wallet/unlock", "tok", &[("passphrase", "frost-pass")])).status, 200);

        // Change passphrase.
        let r = d.handle(&req(
            "POST",
            "/api/wallet/passphrase",
            "tok",
            &[("current", "frost-pass"), ("next", "new-pass"), ("confirm", "new-pass")],
        ));
        assert_eq!(r.status, 200);
        assert_eq!(d.handle(&req("POST", "/api/wallet/lock", "tok", &[])).status, 200);
        assert_eq!(d.handle(&req("POST", "/api/wallet/unlock", "tok", &[("passphrase", "frost-pass")])).status, 401);
        assert_eq!(d.handle(&req("POST", "/api/wallet/unlock", "tok", &[("passphrase", "new-pass")])).status, 200);

        let _ = fs::remove_dir_all(Path::new(&path).parent().unwrap());
    }

    #[test]
    fn restore_rejects_bad_phrase_and_accepts_valid_phrase() {
        let path = temp_wallet("restore");
        let d = Dashboard::new("127.0.0.1:8334".parse().unwrap(), "tok".into(), path.clone());

        assert_eq!(
            d.handle(&req("POST", "/api/wallet/restore", "tok", &[("phrase", "abandon abandon")])).status,
            400
        );

        let seed = [42u8; 32];
        let phrase = keyfile::phrase(&seed);
        let r = d.handle(&req(
            "POST",
            "/api/wallet/restore",
            "tok",
            &[("phrase", &phrase), ("passphrase", ""), ("confirm", "")],
        ));
        assert_eq!(r.status, 200);
        let body = String::from_utf8(r.body).unwrap();
        let expected_addr = addr(&Account::derive(&network_seed(&seed), 0, true));
        assert!(body.contains(&expected_addr));

        let _ = fs::remove_dir_all(Path::new(&path).parent().unwrap());
    }
}
