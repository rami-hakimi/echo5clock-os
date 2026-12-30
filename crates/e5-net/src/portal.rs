//! The setup page: Wi-Fi, the wake word and the key for Home Assistant.
//!
//! It exists only while setup is open and is reached over the clock's own encrypted network. No scripts,
//! no files from elsewhere. The saved Wi-Fi password is never shown.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::http::{self, Bad, Request, escape};
use crate::wifi::{Network, Passphrase, Security, Seen, Ssid};

/// What the page shows.
#[derive(Clone, Default)]
pub struct Page {
    /// Networks in range.
    pub networks: Vec<Seen>,
    /// A network is being tried.
    pub busy: bool,
    /// The network works.
    pub done: bool,
    /// Why the last choice failed.
    pub problem: Option<String>,
    /// Key to type into Home Assistant.
    pub key: String,
    /// The wake word, if a model is installed.
    pub wake_word: Option<WakeWord>,
}

/// The wake word as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WakeWord {
    /// What to say.
    pub phrase: String,
    /// Whether the clock listens for it.
    pub on: bool,
}

/// What the person at the page wants.
#[derive(Clone, Debug)]
pub enum Choice {
    /// Join this network.
    Network(Network),
    /// Listen for the wake word, or stop.
    WakeWord(bool),
    /// Close setup and go back to the saved network.
    Close,
}

const STYLE: &str = "a{color:inherit}body{font:1rem/1.5 system-ui,sans-serif;max-width:26rem;margin:2rem auto;padding:0 1rem;\
color:#1b1f24;background:#fff}h1{font-size:1.4rem}h2{font-size:1.1rem;margin-top:2rem}label{display:block;\
margin:1rem 0 .3rem;font-weight:600}select,input,button{font:inherit;width:100%;box-sizing:border-box;padding:.6rem;\
border:1px solid #6b7580;border-radius:.4rem}button{margin-top:1.2rem;background:#14539a;color:#fff;border:0}\
.bad{background:#fde8e6;border-left:.3rem solid #b3261e;padding:.6rem}.ok{background:#e4f4e7;border-left:.3rem solid \
#1e7a34;padding:.6rem}code{display:block;overflow-wrap:anywhere;background:#eef1f4;padding:.6rem;border-radius:.4rem}\
small{color:#4a5560}@media(prefers-color-scheme:dark){body{color:#e6e8ea;background:#16191d}select,input{color:inherit;\
background:#22272d}code{background:#22272d}.bad{background:#4a1d1a}.ok{background:#173d22}small{color:#aab3bc}}";

impl Page {
    fn html(&self, token: &str, wrong: Option<&str>) -> String {
        let mut body = String::from("<h1>Clock setup</h1>");
        let problem = wrong.or(self.problem.as_deref());
        if self.done {
            body += "<p class=ok role=status>Connected. The clock has saved this network.</p>";
        } else if self.busy {
            body += "<p role=status>Connecting. This can take half a minute. This page updates by itself.</p>";
        } else {
            if let Some(problem) = problem {
                body += &format!("<p class=bad role=alert>{}. Please try again.</p>", escape(problem));
            }
            body += &self.form(token);
            body += &self.wake_form(token);
        }
        body += &format!(
            "<h2>Home Assistant</h2><p>Add the ESPHome integration, enter this clock's address, and paste this \
             encryption key:</p><code>{}</code><p><small>Anyone with this key can control the clock. Keep it \
             private.</small></p>",
            escape(&self.key)
        );
        if !self.busy && !self.done {
            body += &format!(
                "<h2>Finish</h2><p>Closes this page. The clock goes back to its saved Wi-Fi network, if it has \
                 one.</p><form method=post action=\"/close\"><input type=hidden name=token value=\"{token}\">\
                 <button>Close setup</button></form>"
            );
        }
        let refresh = if self.busy { "<meta http-equiv=refresh content=2>" } else { "" };
        format!(
            "<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport \
             content=\"width=device-width\">{refresh}<title>Clock setup</title><style>{STYLE}</style></head>\
             <body>{body}</body></html>"
        )
    }

    fn wake_form(&self, token: &str) -> String {
        let Some(word) = &self.wake_word else {
            return "<h2>Wake word</h2><p>Off. No wake word is installed.</p>".into();
        };
        let phrase = escape(&word.phrase);
        let (state, change, button) = if word.on {
            (format!("<b>On.</b> The clock listens for “{phrase}”."), "off", "Switch off")
        } else {
            (format!("<b>Off.</b> The clock does not listen for “{phrase}”."), "on", "Switch on")
        };
        format!(
            "<h2>Wake word</h2><p>{state}</p><form method=post action=\"/wake-word\">\
             <input type=hidden name=token value=\"{token}\"><input type=hidden name=listen value={change}>\
             <button>{button}</button></form><p><small>The clock looks for the wake word by itself and sends nothing \
             before it is said. The microphone button always wins: when muted, the clock hears nothing. Home \
             Assistant can switch this off, but not on.</small></p>"
        )
    }

    fn form(&self, token: &str) -> String {
        let mut names = Vec::new();
        let mut options = String::new();
        for n in self.networks.iter().filter(|n| n.security == Security::Password) {
            if !names.contains(&&n.ssid) {
                names.push(&n.ssid);
                let name = escape(n.ssid.as_str());
                options += &format!("<option value=\"{name}\">{name}</option>");
            }
        }
        if options.is_empty() {
            return "<p>No suitable Wi-Fi network was found. The clock needs one with a WPA2 or WPA3 password.</p>\
                    <p><a href=\"/\">Search again</a></p>"
                .into();
        }
        format!(
            "<form method=post action=\"/join\"><input type=hidden name=token value=\"{token}\">\
             <label for=s>Wi-Fi network</label><select id=s name=ssid>{options}</select>\
             <label for=p>Password</label><input id=p name=password type=password minlength=8 maxlength=63 required \
             autocomplete=off><button>Connect</button></form>\
             <p><small>Networks without a password are not listed. <a href=\"/\">Search again</a></small></p>"
        )
    }
}

/// Secret that ties a form to this page, so that another web site cannot send it.
fn new_token() -> Result<String, String> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(random.iter().map(|b| format!("{b:02x}")).collect())
}

/// Answers one request: status, page, and what was chosen, if anything.
fn answer(request: &Request, page: &Page, host: &str, token: &str) -> (&'static str, String, Option<Choice>) {
    let plain = |status, text: &str| (status, format!("<!doctype html><title>{text}</title><p>{text}</p>"), None);
    // A foreign site pointing its own name at this address would send that name here.
    if request.host != host {
        return plain("421 Misdirected Request", "Wrong address");
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => ("200 OK", page.html(token, None), None),
        ("POST", action @ ("/join" | "/wake-word" | "/close")) => {
            let foreign = request.origin.as_ref().is_some_and(|o| *o != format!("http://{host}"));
            if foreign || http::field(&request.body, "token").as_deref() != Some(token) {
                return plain("403 Forbidden", "Please open the setup page again");
            }
            if page.busy || page.done {
                return ("409 Conflict", page.html(token, None), None);
            }
            if action == "/close" {
                let text = "Setup is closed. You can leave this page.";
                return ("200 OK", format!("<!doctype html><title>{text}</title><p>{text}</p>"), Some(Choice::Close));
            }
            if action == "/wake-word" {
                // Listening starts only with a clear yes to a word that was shown.
                let on = match http::field(&request.body, "listen").as_deref() {
                    Some("on") => true,
                    Some("off") => false,
                    _ => return plain("400 Bad Request", "Not understood"),
                };
                let Some(word) = &page.wake_word else {
                    return ("409 Conflict", page.html(token, None), None);
                };
                let word = Some(WakeWord { on, ..word.clone() });
                let html = Page { wake_word: word, ..page.clone() }.html(token, None);
                return ("200 OK", html, Some(Choice::WakeWord(on)));
            }
            let ssid = http::field(&request.body, "ssid").and_then(|s| Ssid::new(&s));
            // Only networks that were offered, so that a request cannot name an unprotected one.
            let ssid = ssid.filter(|s| page.networks.iter().any(|n| n.ssid == *s && n.security == Security::Password));
            let Some(ssid) = ssid else {
                return ("400 Bad Request", page.html(token, Some("That network is not available")), None);
            };
            let password = http::field(&request.body, "password").and_then(|p| Passphrase::new(&p));
            let Some(password) = password else {
                let text = "A Wi-Fi password has 8 to 63 letters, digits or signs";
                return ("400 Bad Request", page.html(token, Some(text)), None);
            };
            let busy = Page { busy: true, ..page.clone() };
            ("200 OK", busy.html(token, None), Some(Choice::Network(Network { ssid, password })))
        }
        ("GET" | "HEAD", _) => plain("404 Not Found", "Not found"),
        _ => plain("405 Method Not Allowed", "Not allowed"),
    }
}

struct Shared {
    page: Mutex<Page>,
    stop: AtomicBool,
    host: String,
    token: String,
}

/// The page's web server. Dropping it closes the page.
pub struct Portal {
    shared: Arc<Shared>,
    chosen: Receiver<Choice>,
    thread: Option<JoinHandle<()>>,
    address: SocketAddr,
}

impl Portal {
    /// Opens the page.
    pub fn open(address: SocketAddr, page: Page) -> Result<Self, String> {
        let text = |e: std::io::Error| format!("setup page: {e}");
        let socket = TcpListener::bind(address).map_err(text)?;
        socket.set_nonblocking(true).map_err(text)?;
        let address = socket.local_addr().map_err(text)?;
        let host = if address.port() == 80 { address.ip().to_string() } else { address.to_string() };
        let shared =
            Arc::new(Shared { page: Mutex::new(page), stop: AtomicBool::new(false), host, token: new_token()? });
        let (sender, chosen) = sync_channel(4);
        let for_thread = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("setup page".into())
            .spawn(move || serve(&socket, &for_thread, &sender))
            .map_err(text)?;
        Ok(Self { shared, chosen, thread: Some(thread), address })
    }

    /// Where the page is.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Changes what the page shows.
    pub fn show(&self, page: Page) {
        *self.shared.page.lock().unwrap_or_else(PoisonError::into_inner) = page;
    }

    /// The next thing the person chose.
    pub fn chosen(&self) -> Option<Choice> {
        self.chosen.try_recv().ok()
    }
}

impl Drop for Portal {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(socket: &TcpListener, shared: &Shared, chosen: &SyncSender<Choice>) {
    std::thread::scope(|scope| {
        let active = Arc::new(());
        while !shared.stop.load(Ordering::Relaxed) {
            match socket.accept() {
                // A few at once, so that one slow visitor does not block the person setting up the clock.
                Ok((stream, _)) if Arc::strong_count(&active) <= 8 => {
                    let guest = Arc::clone(&active);
                    scope.spawn(move || {
                        visit(stream, shared, chosen);
                        drop(guest);
                    });
                }
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    });
}

fn visit(mut stream: TcpStream, shared: &Shared, chosen: &SyncSender<Choice>) {
    if stream.set_nonblocking(false).is_err() {
        return;
    }
    let (status, html) = match http::read(&mut stream) {
        Err(Bad::Gone) => return,
        Err(Bad::TooLong) => ("413 Content Too Large", String::from("<!doctype html><p>Too long</p>")),
        Err(Bad::Format) => ("400 Bad Request", String::from("<!doctype html><p>Not understood</p>")),
        Ok(request) => {
            // Locked until the choice is noted, so that two visitors cannot both choose a network.
            let mut page = shared.page.lock().unwrap_or_else(PoisonError::into_inner);
            let (status, html, choice) = answer(&request, &page, &shared.host, &shared.token);
            match choice {
                None => (status, html),
                Some(choice) => {
                    let joins = matches!(choice, Choice::Network(_));
                    if chosen.try_send(choice).is_ok() {
                        // At once, so that reloading the page does not show the form again.
                        page.busy |= joins;
                        (status, html)
                    } else {
                        ("503 Service Unavailable", "<!doctype html><p>Busy. Please try again.</p>".into())
                    }
                }
            }
        }
    };
    // The visitor may have left; there is nobody to tell.
    let _ = http::reply(&mut stream, status, &html);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn page() -> Page {
        let seen = |name: &str, security| Seen { ssid: Ssid::new(name).unwrap(), signal: -50, security };
        Page {
            networks: vec![
                seen("Home & <Garden>", Security::Password),
                seen("Free", Security::Unsupported),
                seen("Home & <Garden>", Security::Password),
            ],
            key: "KEY=".into(),
            ..Page::default()
        }
    }

    fn post(body: &str) -> Request {
        Request {
            method: "POST".into(),
            path: "/join".into(),
            host: "clock".into(),
            origin: Some("http://clock".into()),
            body: body.into(),
        }
    }

    fn network(choice: Option<Choice>) -> Network {
        let Some(Choice::Network(network)) = choice else { panic!("{choice:?}") };
        network
    }

    #[test]
    fn the_wake_word_is_switched_only_by_a_clear_answer() {
        let with = |on| Page { wake_word: Some(WakeWord { phrase: "Okay <Nabu>".into(), on }), ..page() };
        let send =
            |page: &Page, body: &str| answer(&Request { path: "/wake-word".into(), ..post(body) }, page, "clock", "T");
        assert!(with(false).html("T", None).contains("<b>Off.</b> The clock does not listen for “Okay &lt;Nabu&gt;”"));
        let (status, html, choice) = send(&with(false), "token=T&listen=on");
        assert!(status == "200 OK" && html.contains("<b>On.</b>") && matches!(choice, Some(Choice::WakeWord(true))));
        assert!(matches!(send(&with(true), "token=T&listen=off").2, Some(Choice::WakeWord(false))));
        for (body, want) in [
            ("listen=on", "403"),
            ("token=U&listen=on", "403"),
            ("token=T", "400"),
            ("token=T&listen=yes", "400"),
            ("token=T&listen=on&listen=on", "400"),
        ] {
            let (status, _, choice) = send(&with(false), body);
            assert!(status.starts_with(want) && choice.is_none(), "{body}: {status}");
        }
        assert!(send(&page(), "token=T&listen=on").0.starts_with("409"), "nothing installed");
        for closed in [Page { busy: true, ..with(false) }, Page { done: true, ..with(false) }] {
            assert!(send(&closed, "token=T&listen=on").2.is_none() && !closed.html("T", None).contains("/wake-word"));
        }
        let mut read = Request { method: "GET".into(), path: "/wake-word".into(), ..post("token=T&listen=on") };
        assert!(answer(&read, &with(false), "clock", "T").2.is_none(), "a link cannot switch it");
        (read.method, read.path) = ("POST".into(), "/close".into());
        assert!(matches!(answer(&read, &with(false), "clock", "T").2, Some(Choice::Close)));
        read.body = b"token=U".to_vec();
        assert!(answer(&read, &with(false), "clock", "T").2.is_none());
    }

    const FORM: &str = "token=T&ssid=Home+%26+%3CGarden%3E&password=";

    #[test]
    fn a_choice_is_taken() {
        let (status, html, choice) = answer(&post(&format!("{FORM}long+enough")), &page(), "clock", "T");
        assert_eq!(status, "200 OK");
        let network = network(choice);
        assert_eq!((network.ssid.as_str(), network.password.reveal()), ("Home & <Garden>", "long enough"));
        assert!(!html.contains("long enough"), "the password is never sent back");
    }

    #[test]
    fn everything_else_is_refused() {
        let good = post(&format!("{FORM}long+enough"));
        let mut cases = vec![
            ("403", post("ssid=Home&password=long+enough")),
            (
                "403",
                Request {
                    body: good.body.iter().map(|b| if *b == b'T' { b'U' } else { *b }).collect(),
                    ..good.clone()
                },
            ),
            ("403", Request { origin: Some("http://evil.example".into()), ..good.clone() }),
            ("421", Request { host: "evil.example".into(), ..good.clone() }),
            ("400", post(&format!("{FORM}short"))),
            ("400", post(&format!("{FORM}%00%00%00%00%00%00%00%00"))),
            ("400", post("token=T&ssid=Free&password=long+enough")),
            ("400", post("token=T&ssid=Unknown&password=long+enough")),
            (
                "404",
                Request { method: "GET".into(), path: "/secrets".into(), host: "clock".into(), ..Request::default() },
            ),
        ];
        cases.push(("405", Request { method: "PUT".into(), ..good.clone() }));
        for (want, request) in cases {
            let (status, _, choice) = answer(&request, &page(), "clock", "T");
            assert!(status.starts_with(want) && choice.is_none(), "{want}: {status} {request:?}");
        }
        let busy = Page { busy: true, ..page() };
        assert!(answer(&good, &busy, "clock", "T").2.is_none());
    }

    #[test]
    fn names_are_escaped_and_open_networks_left_out() {
        let html = page().html("T", None);
        assert_eq!(html.matches("<option").count(), 1);
        assert!(html.contains("Home &amp; &lt;Garden&gt;") && !html.contains("<Garden>") && !html.contains("Free"));
        assert!(!html.contains("<script"));
    }

    fn visit_with(portal: &Portal, text: &str) -> String {
        let mut s = TcpStream::connect(portal.address()).unwrap();
        s.write_all(text.replace("HOST", &portal.address().to_string()).as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    #[test]
    fn over_the_network() {
        let portal = Portal::open(([127, 0, 0, 1], 0).into(), page()).unwrap();
        // Visitors that send nothing do not block anyone.
        let idle: Vec<_> = (0..5).map(|_| TcpStream::connect(portal.address()).unwrap()).collect();
        let first = visit_with(&portal, "GET / HTTP/1.1\r\nHost: HOST\r\n\r\n");
        assert!(first.starts_with("HTTP/1.1 200 OK") && first.contains("default-src 'none'"));
        let token = first.split("name=token value=\"").nth(1).unwrap().split('"').next().unwrap();
        let body = format!("{FORM}long+enough").replace("token=T", &format!("token={token}"));
        let join = format!("POST /join HTTP/1.1\r\nHost: HOST\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        assert!(visit_with(&portal, &join).contains("Connecting"));
        assert_eq!(network(portal.chosen()).password.reveal(), "long enough");
        assert!(visit_with(&portal, &join).starts_with("HTTP/1.1 409"), "only once");
        assert!(portal.chosen().is_none());
        assert!(visit_with(&portal, "GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n").starts_with("HTTP/1.1 421"));
        assert!(visit_with(&portal, "nonsense\r\n\r\n").starts_with("HTTP/1.1 400"));
        drop(idle);
        let address = portal.address();
        drop(portal);
        assert!(TcpStream::connect(address).is_err(), "closed means closed");
    }
}
