//! Multiplayer Host Game and Join Game page state, LAN discovery, and drawing.

use game::netplay::lobby::HostInfo;
use game::netplay::reach;
use std::net::SocketAddr;
use std::sync::mpsc;
use std::time::Instant;

/// Multiplayer's Host Game or Join Game page.
pub enum MpPage {
    Host(Box<ui::lobby::HostSetup>),
    Join(Box<JoinScreen>),
}

/// Join Game: the page, the LAN browser's socket and an address lookup.
pub struct JoinScreen {
    pub(super) page: ui::lobby::JoinPage,
    pub(super) browser: Option<(net::LanBrowser, net::UdpTransport)>,
    pub(super) clock: net::RealClock,
    pub(super) resolving: Option<(String, mpsc::Receiver<std::io::Result<SocketAddr>>)>,
    /// The latest "Test connection" (LAN §5b).
    pub(super) test: Option<TestRun>,
    /// The broadcast targets and each recent game's IPv4 address (by
    /// index of the page's recent games), as last looked up.
    broadcasts: Vec<SocketAddr>,
    recent_addrs: Vec<Option<SocketAddr>>,
    /// The lookup in flight: the addresses asked, and the answer.
    lookup: Option<(Vec<String>, mpsc::Receiver<TargetLookup>)>,
    looked_up: Option<Instant>,
}

/// How often Join Game looks its targets up again (a VPN coming up, an
/// adapter added, a name that now resolves).
const LOOKUP_EVERY_SECS: f32 = 30.0;

/// One lookup of the browser's targets: the broadcasts, then each recent
/// game's IPv4 address.
type TargetLookup = (Vec<SocketAddr>, Vec<Option<SocketAddr>>);

/// A recent game's address as the browser can ask it: IPv4 only (the
/// browser's socket is IPv4); a name that does not resolve is `None`.
pub(super) fn resolve_v4(addr: &str) -> Option<SocketAddr> {
    match net::transport::resolve(addr, net::DEFAULT_PORT) {
        Ok(a @ SocketAddr::V4(_)) => Some(a),
        _ => None,
    }
}

/// The browser's targets: the broadcasts, then the recent games'
/// addresses, once each.
pub(in crate::windowed) fn join_targets(
    broadcasts: &[SocketAddr],
    recent: &[Option<SocketAddr>],
) -> Vec<SocketAddr> {
    let mut v: Vec<SocketAddr> = Vec::new();
    for a in broadcasts.iter().chain(recent.iter().flatten()) {
        if !v.contains(a) {
            v.push(*a);
        }
    }
    v
}

/// A guest's entry in the recent games: the host's name from the row the
/// player pressed (until the roster names him), whether the host accepted
/// (the entry is written), and the mode of the round last loaded.
#[derive(Clone, Debug, Default)]
pub struct RecentNote {
    pub name_hint: String,
    pub recorded: bool,
    pub mode: String,
}

/// A "Test connection" of a typed address: its lookup, then the test.
pub enum TestRun {
    Resolving(String, mpsc::Receiver<std::io::Result<SocketAddr>>),
    Running(String, Box<reach::ConnectionTest>, net::UdpTransport),
    /// Decided, or failed before asking: the line to keep showing.
    Said(String),
}

impl TestRun {
    pub(super) fn start(text: String) -> Self {
        let (tx, rx) = mpsc::channel();
        let lookup = text.clone();
        // DNS can take seconds: off the frame loop.
        std::thread::spawn(move || {
            let _ = tx.send(net::transport::resolve(&lookup, net::DEFAULT_PORT));
        });
        TestRun::Resolving(text, rx)
    }

    /// One frame: the lookup's answer, the test's datagrams.
    pub(super) fn pump(&mut self, now: net::Micros, build: &str) {
        let next = match self {
            TestRun::Resolving(text, rx) => match rx.try_recv() {
                Ok(Ok(addr)) => match net::UdpTransport::client() {
                    Ok(t) => Some(TestRun::Running(
                        std::mem::take(text),
                        Box::new(reach::ConnectionTest::new(addr)),
                        t,
                    )),
                    Err(e) => Some(TestRun::Said(format!("Cannot open a UDP port: {e}"))),
                },
                Ok(Err(e)) => Some(TestRun::Said(format!("Cannot find {text}: {e}"))),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(TestRun::Said(format!("Cannot find {text}: lookup failed")))
                }
            },
            TestRun::Running(text, test, t) => {
                let state = test.pump(now, t, build);
                (*state != reach::TestState::Testing)
                    .then(|| TestRun::Said(reach::test_text(text, state)))
            }
            TestRun::Said(_) => None,
        };
        if let Some(n) = next {
            *self = n;
        }
    }

    /// The Join page's line.
    pub(super) fn line(&self) -> String {
        match self {
            TestRun::Resolving(text, _) => format!("Looking up {text}\u{2026}"),
            TestRun::Running(text, test, _) => reach::test_text(text, test.state()),
            TestRun::Said(line) => line.clone(),
        }
    }
}

/// The Host page's endpoints (LAN §5b, #181), looked
/// up again every few seconds (two UDP connects, nothing sent).
pub(super) fn host_addresses(port: Option<u16>) -> Vec<String> {
    use std::sync::Mutex;
    type Found = Option<(Instant, Vec<(std::net::Ipv4Addr, bool)>)>;
    static ADDRS: Mutex<Found> = Mutex::new(None);
    let mut cache = ADDRS.lock().unwrap_or_else(|e| e.into_inner());
    if cache
        .as_ref()
        .is_none_or(|(at, _)| at.elapsed().as_secs_f32() > 5.0)
    {
        *cache = Some((Instant::now(), reach::local_ipv4s()));
    }
    let addrs = cache.as_ref().map(|c| c.1.clone()).unwrap_or_default();
    reach::host_addresses(&addrs, port)
}

/// The broadcast targets: the limited broadcast, and each IPv4 adapter's
/// directed broadcast (`reach::directed_broadcasts`), on the default port.
pub fn browse_targets() -> Vec<SocketAddr> {
    let mut v = net::LanBrowser::default_targets();
    for b in reach::directed_broadcasts(&reach::ipv4_interfaces()) {
        v.push(SocketAddr::from((b, net::DEFAULT_PORT)));
    }
    v
}

impl MpPage {
    pub fn host() -> Self {
        let cheats: Vec<(&'static str, &'static str)> = core::sim::Cheats::default()
            .entries()
            .iter()
            .map(|e| (e.0, e.1))
            .collect();
        MpPage::Host(Box::new(ui::lobby::HostSetup::new(
            &cheats,
            net::DEFAULT_PORT,
        )))
    }

    /// Join Game with this computer's recent games. The browser starts on
    /// the limited broadcast; the adapters' broadcasts and the recent
    /// games' addresses join it when their lookup (off the frame loop)
    /// answers.
    pub fn join(recent: Vec<ui::lobby::RecentRow>) -> Self {
        let browser = net::UdpTransport::client()
            .map_err(|e| eprintln!("lan browser: {e}"))
            .ok()
            .map(|t| (net::LanBrowser::new(Vec::new()), t));
        let n = recent.len();
        MpPage::Join(Box::new(JoinScreen {
            page: ui::lobby::JoinPage::new(recent),
            browser,
            clock: net::RealClock::new(),
            resolving: None,
            test: None,
            broadcasts: net::LanBrowser::default_targets(),
            recent_addrs: vec![None; n],
            lookup: None,
            looked_up: None,
        }))
    }
}

impl JoinScreen {
    /// Starts a lookup of the targets when one is due; takes its answer.
    pub(super) fn pump_targets(&mut self) {
        let addrs: Vec<String> = self.page.recent.iter().map(|r| r.addr.clone()).collect();
        if let Some((asked, rx)) = &self.lookup {
            match rx.try_recv() {
                Ok((broadcasts, resolved)) => {
                    // A forget while it ran: ask again.
                    if *asked == addrs {
                        self.broadcasts = broadcasts;
                        self.recent_addrs = resolved;
                    } else {
                        self.looked_up = None;
                    }
                    self.lookup = None;
                    self.retarget();
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.lookup = None,
            }
        }
        let due = self
            .looked_up
            .is_none_or(|t| t.elapsed().as_secs_f32() >= LOOKUP_EVERY_SECS);
        if self.lookup.is_none() && due {
            self.looked_up = Some(Instant::now());
            let (tx, rx) = mpsc::channel();
            let asked = addrs.clone();
            // DNS (a MagicDNS name) can take seconds: off the frame loop.
            std::thread::spawn(move || {
                let resolved = asked.iter().map(|a| resolve_v4(a)).collect();
                let _ = tx.send((browse_targets(), resolved));
            });
            self.lookup = Some((addrs, rx));
        }
    }

    fn retarget(&mut self) {
        if let Some((b, _)) = self.browser.as_mut() {
            b.set_targets(join_targets(&self.broadcasts, &self.recent_addrs));
        }
    }

    /// Recent game `i` was forgotten: its row and address go.
    pub(super) fn forgot(&mut self, i: usize, rows: Vec<ui::lobby::RecentRow>) {
        if i < self.recent_addrs.len() {
            self.recent_addrs.remove(i);
        }
        self.recent_addrs.resize(rows.len(), None);
        self.page.set_recent(rows);
        self.retarget();
    }

    /// The hosts heard, split between the recent games and the rest.
    pub(super) fn hosts_heard(&mut self, build: &str) {
        let Some((b, _)) = self.browser.as_ref() else {
            return;
        };
        let heard = b
            .hosts()
            .into_iter()
            .map(|h| {
                let info = HostInfo::of_found(&h);
                game::netplay::recent::Heard {
                    addr: h.addr,
                    session: info.session,
                    row: ui::lobby::FoundRow {
                        addr: h.addr.to_string(),
                        refusal: info.refusal(build),
                        name: if info.name.is_empty() {
                            h.addr.ip().to_string()
                        } else {
                            info.name
                        },
                        map: info.map,
                        mode: info.mode,
                        players: format!("{}/{}", info.players, info.max_players),
                        ping_ms: h.rtt.as_millis_f64().round() as u32,
                    },
                }
            })
            .collect();
        let (hosts, live) = game::netplay::recent::merge(heard, &self.recent_addrs);
        self.page.set_hosts(hosts, live);
    }

    /// The host name a Connect of `text` is pressing, if a row shows one.
    pub(super) fn name_for(&self, text: &str) -> String {
        let p = &self.page;
        p.hosts
            .iter()
            .chain(p.recent.iter().filter_map(|r| r.live.as_ref()))
            .find(|h| h.addr == text)
            .map(|h| h.name.clone())
            .or_else(|| {
                p.recent
                    .iter()
                    .find(|r| r.addr == text)
                    .map(|r| r.live.as_ref().map_or(r.name.clone(), |h| h.name.clone()))
            })
            .unwrap_or_default()
    }
}

/// Draws a Multiplayer page.
pub fn draw_mp(ctx: &ui::egui::Context, page: &mut MpPage) -> ui::lobby::PageDraw {
    use ui::egui::Color32;
    let help = (
        "Up / Down choose, Left / Right change, Enter selects, Escape goes back".to_owned(),
        Color32::GRAY,
    );
    match page {
        MpPage::Host(h) => {
            let rows = h.rows();
            let mut lines = Vec::new();
            if let Some(m) = &h.message {
                lines.push((m.clone(), Color32::from_rgb(255, 160, 120)));
            }
            for l in host_addresses(h.parsed_port()) {
                lines.push((l, Color32::from_rgb(170, 210, 255)));
            }
            if cfg!(target_os = "macos") {
                lines.push((
                    "macOS: allow incoming connections when asked; on macOS 15 also allow \
                     Local Network for openbf (System Settings \u{2192} Privacy & Security)"
                        .to_owned(),
                    Color32::GRAY,
                ));
            }
            let cursor = h.cursor;
            let focus = std::mem::take(&mut h.focus_text);
            ui::lobby::draw_host_page(ctx, &rows, cursor, h.text_mut(), focus, &lines)
        }
        MpPage::Join(j) => {
            let rows = j.page.rows();
            let mut lines = Vec::new();
            let live = j.page.recent.iter().any(|r| r.live.is_some());
            if j.page.hosts.is_empty() && !live {
                lines.push((
                    "Looking for games on this network\u{2026}".to_owned(),
                    Color32::LIGHT_GRAY,
                ));
            }
            lines.push((
                "Over Tailscale or WireGuard, games you joined before appear under Recent \
                 games; a new one needs its address once."
                    .to_owned(),
                Color32::GRAY,
            ));
            if !j.page.recent.is_empty() {
                lines.push((
                    "Square / Space / right-click forgets the selected recent game".to_owned(),
                    Color32::GRAY,
                ));
            }
            if let Some(m) = &j.page.status {
                lines.push((m.clone(), Color32::from_rgb(255, 210, 120)));
            }
            if let Some(t) = &j.test {
                lines.push((t.line(), Color32::from_rgb(170, 210, 255)));
            }
            lines.push(help);
            let cursor = j.page.cursor;
            let focus = std::mem::take(&mut j.page.focus_text);
            let text = j.page.text_mut();
            ui::lobby::draw_page(ctx, "LAN: Join Game", &rows, cursor, text, focus, &lines)
        }
    }
}
