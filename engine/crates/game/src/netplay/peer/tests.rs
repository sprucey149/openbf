use super::*;

/// Issue #168, first VPN playtest: a guest's strikes (LAN §4.7) count
/// per round, and the host's word that its own game was corrected is a
/// line for this round only, never a strike.
#[test]
fn a_guests_strikes_are_per_round_and_the_hosts_correction_is_no_strike() {
    let host: std::net::SocketAddr = ([10, 0, 0, 1], net::DEFAULT_PORT).into();
    let mut core =
        net::ClientCore::new(net::ClientConfig::new("b", "G", 1), host, net::Micros::ZERO);
    let mut peer = Peer::client();
    peer.report_dir = None;
    let setup = RoundSetup::instant_action(
        "bf2_kas2",
        "con",
        ["rep".into(), "cis".into()],
        &ui::shell::SessionOptions::default(),
        &crate::profile::Profile::default(),
    )
    .encode();
    let mut walk = WalkSim::new(1, glam::Vec3::ZERO, None);
    let mut load = |peer: &mut Peer, core: &mut net::ClientCore, round_id, joining| {
        let mut out = Vec::new();
        peer.client_event(
            core,
            ClientEvent::LoadRound {
                round_id,
                joining,
                log_len: 0,
                setup: setup.clone(),
                roster: Vec::new(),
            },
            &mut out,
        );
        peer.round_built(core, &mut walk);
        if !joining {
            peer.client_event(
                core,
                ClientEvent::Start {
                    round_id,
                    begin_in_us: 0,
                },
                &mut out,
            );
        }
        assert!(matches!(peer.mode(), Mode::Playing | Mode::CatchingUp));
    };
    let event = |peer: &mut Peer, core: &mut net::ClientCore, e| {
        let mut out = Vec::new();
        peer.client_event(core, e, &mut out);
        out.into_iter()
            .filter(|n| !matches!(n, Notice::DesyncReport(_)))
            .collect::<Vec<_>>()
    };
    let desync = |tick| ClientEvent::Desync {
        tick,
        host_hash: 1,
        host_build: "b".into(),
        host_target: String::new(),
    };
    let corrected =
        |round_id, tick| ClientEvent::Notice(PeerNotice::HostCorrected { round_id, tick }.encode());
    let ended = |round_id| ClientEvent::Notice(PeerNotice::RoundAbandoned { round_id }.encode());
    // The first notice of each event, by name.
    let first = |n: Vec<Notice>| {
        n.first()
            .map_or_else(|| "none".to_owned(), |n| format!("{n:?}"))
    };
    let rejoin = "Desync { slot: 0, tick: ";
    // Round 1: one desync late in the round, a rejoin.
    load(&mut peer, &mut core, 1, false);
    assert!(first(event(&mut peer, &mut core, desync(3000))).starts_with(rejoin));
    // Round 2: one early in it is the round's first, a rejoin.
    load(&mut peer, &mut core, 2, false);
    assert!(first(event(&mut peer, &mut core, desync(30))).starts_with(rejoin));
    // A second in the same round: the lobby.
    load(&mut peer, &mut core, 2, true);
    assert_eq!(
        first(event(&mut peer, &mut core, desync(60))),
        "DesyncAgain { tick: 60 }"
    );
    // Round 3: the host corrected its own game; a line, no strike.
    load(&mut peer, &mut core, 3, false);
    assert_eq!(
        first(event(&mut peer, &mut core, corrected(3, 30))),
        "HostDiverged { tick: 30, slots: [] }"
    );
    assert_eq!(first(event(&mut peer, &mut core, corrected(2, 60))), "none");
    assert_eq!(first(event(&mut peer, &mut core, ended(2))), "none");
    assert!(first(event(&mut peer, &mut core, desync(90))).starts_with(rejoin));
    load(&mut peer, &mut core, 3, true);
    assert_eq!(
        first(event(&mut peer, &mut core, desync(120))),
        "DesyncAgain { tick: 120 }"
    );
    load(&mut peer, &mut core, 4, false);
    assert!(first(event(&mut peer, &mut core, ended(4))).starts_with("RoundAbandoned"));
}

/// Third review of issue #168: a mismatch at tick T drops a checkpoint
/// candidate of tick T or later (it may be the parted game's) and keeps
/// an older one; no candidate is promoted while a check runs; and a
/// mismatch once the round is over is neither checked nor told.
#[test]
fn a_mismatch_drops_a_later_candidate_and_a_check_holds_promotion() {
    let mut core = net::HostCore::new(net::HostConfig::new("b", "Host"));
    let walk = WalkSim::new(1, glam::Vec3::ZERO, None);
    let candidate = |tick| {
        Some(Box::new(super::super::selfcheck::Checkpoint::of(
            tick,
            &walk,
            None,
            &HashRing::default(),
        )))
    };
    let desync = |tick| NetEvent::Desync {
        round_id: 1,
        slot: 1,
        tick,
        host_hash: 1,
        peer_hash: 2,
    };
    let mut peer = Peer::host();
    peer.report_dir = None;
    (peer.round_id, peer.mode) = (1, Mode::Playing);
    let mut out = Vec::new();
    // Without a rebuild every mismatch is the guest's: told at once.
    peer.candidate = candidate(300);
    peer.host_event(&mut core, desync(300), &mut out);
    assert!(peer.candidate.is_none(), "a candidate of the tick goes");
    assert_eq!(peer.stats.desyncs, 1);
    peer.reported.clear();
    peer.candidate = candidate(300);
    peer.host_event(&mut core, desync(330), &mut out);
    assert_eq!(peer.candidate.as_ref().map(|c| c.tick), Some(300));
    // A check in flight (its build fails; its verdict not yet polled).
    peer.reported.clear();
    peer.rebuild = Some(super::super::Rebuild::Inline(Box::new(
        |_: &RoundSetup, _: u8| anyhow::bail!("no build here"),
    )));
    peer.setup = Some(super::super::tests::setup());
    for tick in 0..=400 {
        peer.log.push(&TickBundle {
            tick,
            ..TickBundle::default()
        });
    }
    peer.host_event(&mut core, desync(360), &mut out);
    assert!(peer.checking());
    peer.host_event(
        &mut core,
        NetEvent::HashesAgreed {
            round_id: 1,
            tick: 390,
        },
        &mut out,
    );
    assert!(peer.checkpoint.is_none(), "no promotion while checking");
    assert_eq!(peer.candidate.as_ref().map(|c| c.tick), Some(300));
    // The round over: nothing checked, nobody told.
    peer.check = None;
    peer.reported.clear();
    peer.mode = Mode::Ended;
    let desyncs = peer.stats.desyncs;
    out.clear();
    peer.host_event(&mut core, desync(390), &mut out);
    assert!(!peer.checking());
    assert_eq!(peer.stats.desyncs, desyncs);
    assert!(out.is_empty(), "{out:?}");
}

/// A guest's `Loaded` before the host's own build is still checked: the
/// mismatch comes with the first poll after the host built its round.
#[test]
fn a_digest_that_arrives_before_the_hosts_build_is_still_checked() {
    let mut core = net::HostCore::new(net::HostConfig::new("b", "Host"));
    let mut peer = Peer::host();
    peer.round_id = 1;
    let mut out = Vec::new();
    for (slot, digest) in [(1, 5), (2, 7)] {
        peer.host_event(
            &mut core,
            NetEvent::PeerLoaded {
                slot,
                round_id: 1,
                static_digest: digest,
                hash0: 0,
            },
            &mut out,
        );
    }
    assert!(
        matches!(
            out.as_slice(),
            [
                Notice::GuestLoaded { slot: 1 },
                Notice::GuestLoaded { slot: 2 }
            ]
        ),
        "only the log's notices: nothing to compare with yet: {out:?}"
    );
    (peer.static_digest, peer.hash0) = (Some(7), Some(0));
    peer.check_early_digests();
    let n = peer.poll(&mut core);
    assert!(
        matches!(
            n.as_slice(),
            [Notice::DigestMismatch {
                slot: 1,
                theirs: 5,
                ours: 7,
                start: false,
            }]
        ),
        "{n:?}"
    );
    assert_eq!(peer.stats.digest_mismatches, 1);
    assert!(peer.poll(&mut core).is_empty(), "said once");
}

#[test]
fn host_ignores_lifecycle_events_from_the_previous_round() {
    let mut core = net::HostCore::new(net::HostConfig::new("b", "Host"));
    let mut peer = Peer::host();
    peer.round_id = 2;
    peer.mode = Mode::Loading;
    let mut out = Vec::new();

    for event in [
        NetEvent::PeerLoaded {
            slot: 1,
            round_id: 1,
            static_digest: 3,
            hash0: 4,
        },
        NetEvent::AllLoaded { round_id: 1 },
        NetEvent::RoundStarted {
            round_id: 1,
            lead_us: 0,
        },
        NetEvent::PeerCaughtUp {
            slot: 1,
            round_id: 1,
            tick: 90,
        },
    ] {
        peer.host_event(&mut core, event, &mut out);
    }

    assert_eq!(peer.round_id(), 2);
    assert!(peer.loaded_digests.is_empty() && !peer.all_loaded && !peer.started);
    assert!(out.is_empty(), "{out:?}");
}
