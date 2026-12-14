//! `rime dashboard`: a local web page showing node status, with a switch to pause and resume mining.
//! It listens on loopback only. API calls need the random token printed at startup, a matching Host
//! header (against DNS rebinding), and, for changes, a same-origin Origin header (against cross-site requests).
use crate::http::{self, Request, Response};
use crate::net::{Mining, Msg};
use crate::store::running_node;
use crate::{NET, Res, node};
use rand_core::{OsRng, RngCore};
use std::net::SocketAddr;

pub const USAGE: &str = "usage: rime dashboard [--listen 127.0.0.1:8334]";

struct Dashboard {
    token: String,
    hosts: [String; 2],
}

impl Dashboard {
    fn authorized(&self, r: &Request) -> bool {
        let given = r.headers.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
        // Compare in constant time.
        given.len() == self.token.len() && given.bytes().zip(self.token.bytes()).fold(0, |a, (x, y)| a | (x ^ y)) == 0
    }

    fn handle(&self, r: &Request) -> Response {
        if !r.headers.get("host").is_some_and(|h| self.hosts.contains(h)) {
            return Response::error(403, "unexpected host");
        }
        if r.path == "/" && r.method == "GET" {
            return Response::html(PAGE);
        }
        if !self.authorized(r) {
            return Response::error(403, "missing or wrong token; open the link printed by rime dashboard");
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/api/status") => status(),
            ("POST", "/api/mining") => {
                let host = &r.headers["host"];
                if r.headers.get("origin") != Some(&format!("http://{host}")) {
                    return Response::error(403, "cross-origin request refused");
                }
                let Some(n) = running_node() else { return Response::error(503, "node is not running") };
                match node::call(n, &Msg::SetMining(r.fields.get("on").is_some_and(|v| v == "1"))) {
                    Ok(Msg::Done(e)) if e.is_empty() => status(),
                    Ok(Msg::Done(e)) => Response::error(400, &e),
                    _ => Response::error(503, "node did not respond"),
                }
            }
            _ => Response::error(404, "not found"),
        }
    }
}

/// Node and puzzle status as JSON; also served publicly by the faucet.
pub fn status() -> Response {
    let Some(n) = running_node() else { return Response::json(200, "{\"running\":false}".into()) };
    let (Ok(Msg::Status(s)), Ok(p)) = (node::call(n, &Msg::GetStatus), crate::puzzle::status_json()) else {
        return Response::error(503, "node did not respond");
    };
    let mining = match s.mining {
        Mining::Off => "off",
        Mining::Paused => "paused",
        Mining::On => "on",
    };
    let tip: String = s.tip.iter().map(|b| format!("{b:02x}")).collect();
    Response::json(200, format!(
        "{{\"running\":true,\"network\":\"{}\",\"height\":{},\"tip\":\"{tip}\",\"peers\":{},\"pending\":{},\"supply\":{},\"next_work\":{},\"mining\":\"{mining}\",\"hashes\":{},\"puzzle\":{p}}}",
        NET.name, s.height, s.peers, s.pending, s.supply, s.next_work, s.hashes
    ))
}

pub fn run(args: &[&str]) -> Res {
    let listen: SocketAddr = match args {
        [] => "127.0.0.1:8334".parse()?,
        ["--listen", a] => a.parse().map_err(|_| "invalid listen address")?,
        _ => return Err(USAGE.into()),
    };
    if !listen.ip().is_loopback() {
        return Err("the dashboard controls your node, so it listens on loopback only".into());
    }
    let mut t = [0u8; 24];
    OsRng.try_fill_bytes(&mut t)?;
    let token: String = t.iter().map(|b| format!("{b:02x}")).collect();
    let d = Dashboard { hosts: [format!("{listen}"), format!("localhost:{}", listen.port())], token };
    println!("dashboard: http://{listen}/#{}\nthe link contains an access token; do not share it", d.token);
    http::serve(listen, move |r| d.handle(r))
}

const PAGE: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Rime node</title>
<style>
body{margin:0;background:#000;color:#fff;font:15px/1.5 system-ui,sans-serif}main{max-width:880px;margin:0 auto;padding:48px 24px}
h1{font-weight:500;letter-spacing:-.02em;margin:0 0 4px}.sub{color:#8a8a8a;margin:0 0 32px}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(200px,1fr));gap:1px;background:#1c1c1c;border:1px solid #1c1c1c}
.cell{background:#000;padding:16px}.k{color:#8a8a8a;font-size:12px;text-transform:uppercase;letter-spacing:.06em}
.v{font:20px ui-monospace,monospace;margin-top:4px;word-break:break-all}.accent{color:#9cc2ff}
button{margin-top:24px;min-height:44px;padding:0 20px;background:#9cc2ff;color:#000;border:0;border-radius:6px;font-weight:600;cursor:pointer}
button:disabled{opacity:.4;cursor:default}#err{color:#ff8a8a;margin-top:16px}
</style></head><body><main>
<h1>Rime node</h1><p class="sub" id="sub">connecting...</p>
<div class="grid" id="grid"></div><button id="toggle" disabled>Pause mining</button><div id="err" role="status"></div>
<script>
const saved=sessionStorage.getItem('token'),token=location.hash.slice(1)||saved
if(location.hash){sessionStorage.setItem('token',token);history.replaceState(null,'',location.pathname)}
const $=id=>document.getElementById(id),grid=$('grid'),btn=$('toggle'),err=$('err')
let last=null,mining='off'
const coin=v=>(v/1e8).toLocaleString('en',{maximumFractionDigits:2})+' RIME'
function cell(k,v,accent){const c=document.createElement('div');c.className='cell';c.innerHTML='<div class="k"></div><div class="v"></div>';c.firstChild.textContent=k;c.lastChild.textContent=v;if(accent)c.lastChild.classList.add('accent');return c}
async function api(path,opts={}){const r=await fetch(path,{...opts,headers:{Authorization:'Bearer '+token}});const j=await r.json();if(j.error)throw new Error(j.error);return j}
function render(s){
  if(!s.running){$('sub').textContent='node is not running. Start it with: rime node --mine <wallet>';grid.replaceChildren();btn.disabled=true;return}
  const now=performance.now();let rate='-'
  if(last&&s.hashes>=last.h)rate=Math.round((s.hashes-last.h)/((now-last.t)/1000))+' H/s'
  last={h:s.hashes,t:now};mining=s.mining
  $('sub').textContent=s.network+' · tip '+s.tip.slice(0,16)+'...'
  const p=s.puzzle
  grid.replaceChildren(cell('Height',s.height,true),cell('Peers',s.peers),cell('Pending',s.pending),cell('Mining',s.mining),cell('Hash rate',rate,true),
    cell('Issued',coin(s.supply)),cell('Puzzle round',p.round+' · '+p.phase),cell('Phase ends',p.phase_ends),cell('Prize pool',coin(p.pool)),cell('Reveals',p.reveals))
  btn.disabled=s.mining==='off';btn.textContent=s.mining==='paused'?'Resume mining':'Pause mining'
}
async function tick(){try{render(await api('/api/status'));err.textContent=''}catch(e){err.textContent=e.message}}
btn.onclick=async()=>{btn.disabled=true;try{render(await api('/api/mining',{method:'POST',body:new URLSearchParams({on:mining==='paused'?'1':'0'})}))}catch(e){err.textContent=e.message}}
tick();setInterval(tick,3000)
</script></main></body></html>"#;
