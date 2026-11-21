//! Location sharing: stay connected over Bluetooth and give the camera the
//! phone's location, so it can geotag photos as they are taken.
//!
//! What the camera does (spec/ble.md): after the subscriptions it notifies
//! `01 00` on `FujiGeotagRequest` when it wants a location, and the app answers
//! with `FujiGeotagSet`. Time requests on the same link are answered too, and the
//! link is kept alive with the app's SerialNumber read every 5 s.
//!
//! Beyond the captures (unverified on the camera): once the camera has asked,
//! newer fixes are sent as they arrive (at most every [`MIN_RESEND`]) and the
//! last one is refreshed every [`REFRESH`]; if the camera has not asked within
//! [`UNPROMPTED_AFTER`], one fix is sent anyway.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use fx_proto::ble_payload::{BleDateTime, GeoFix};
use fx_store::Pairing;
use tokio::{sync::watch, time::Instant};

use crate::{Say, clock, connect_paired};

/// The app's keep-alive interval.
pub const KEEPALIVE: Duration = Duration::from_secs(5);
/// Newer fixes are sent no more often than this.
pub const MIN_RESEND: Duration = Duration::from_secs(10);
/// The last fix is sent again (with its own time) this often.
pub const REFRESH: Duration = Duration::from_secs(60);
/// Send one fix without a request if the camera has not asked by then.
pub const UNPROMPTED_AFTER: Duration = Duration::from_secs(10);

/// Value of a request notification.
const REQUEST: [u8; 2] = [0x01, 0x00];

/// A location from the phone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fix {
    pub latitude: f64,
    pub longitude: f64,
    /// Metres above sea level.
    pub altitude: i32,
    /// When it was measured, Unix seconds (UTC); 0 = now.
    pub time: i64,
}

impl Fix {
    fn encode(&self) -> Option<GeoFix> {
        let t = if self.time > 0 {
            BleDateTime::from_unix_utc(self.time)
        } else {
            clock::utc_now()
        };
        GeoFix::new(self.latitude, self.longitude, self.altitude, t)
    }
}

/// What happened on the link, for the UI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShareEvent {
    /// Connected and registered; waiting for the camera's requests.
    Connected,
    /// The camera asked for a location.
    Asked,
    /// The camera asked for the time and got it.
    TimeSet,
    /// A location went to the camera. `asked`: the camera had asked for one.
    Sent { fix: Fix, asked: bool },
}

/// Share `fixes` with the camera until the link drops (an error) or the caller
/// stops polling. `fixes` holds the latest location, `None` while there is none.
pub async fn share_location<C: fx_transport::ble::BleCentral>(
    central: &C,
    pairing: &Pairing,
    fixes: &mut watch::Receiver<Option<Fix>>,
    on_event: &mut (dyn FnMut(ShareEvent) + Send),
    say: Say<'_>,
) -> Result<()> {
    let cam = connect_paired(central, pairing, say).await?;
    let result = async {
        let mut events = cam.subscribe_events().await?;
        on_event(ShareEvent::Connected);
        say("Connected; sharing location with the camera.");

        let start = Instant::now();
        let mut asked = false;
        // A request that came before there was a fix to send.
        let mut owed = false;
        let mut last: Option<(Fix, Instant)> = None;
        let mut keepalive = tokio::time::interval_at(start + KEEPALIVE, KEEPALIVE);
        keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        fixes.mark_changed();

        loop {
            let mut send = false;
            tokio::select! {
                v = events.time_request.recv() => match v {
                    Some(v) if v == REQUEST => {
                        cam.set_time(clock::local_now()).await?;
                        on_event(ShareEvent::TimeSet);
                    }
                    Some(v) => tracing::debug!(value = ?v, "time request value"),
                    None => bail!("the camera disconnected"),
                },
                v = events.geotag_request.recv() => match v {
                    Some(v) if v == REQUEST => {
                        tracing::info!("camera asked for a location");
                        asked = true;
                        owed = true;
                        on_event(ShareEvent::Asked);
                        send = true;
                    }
                    Some(v) => tracing::debug!(value = ?v, "geotag request value"),
                    None => bail!("the camera disconnected"),
                },
                changed = fixes.changed() => {
                    if changed.is_err() {
                        // The feed is gone: nothing more to share.
                        return Ok(());
                    }
                    let fresh = last.is_none_or(|(_, at)| at.elapsed() >= MIN_RESEND);
                    send = owed || ((asked || last.is_some()) && fresh);
                }
                _ = keepalive.tick() => {
                    cam.keepalive().await.context("the camera stopped answering")?;
                    let refresh = last.is_some_and(|(_, at)| at.elapsed() >= REFRESH);
                    let unprompted = last.is_none() && start.elapsed() >= UNPROMPTED_AFTER;
                    send = refresh || unprompted;
                }
            }
            if !send {
                continue;
            }
            let Some(fix) = *fixes.borrow_and_update() else {
                continue;
            };
            let Some(geo) = fix.encode() else {
                tracing::warn!(?fix, "location out of range; not sent");
                continue;
            };
            cam.set_location(geo).await?;
            tracing::info!(asked, "location sent");
            owed = false;
            last = Some((fix, Instant::now()));
            on_event(ShareEvent::Sent { fix, asked });
        }
    }
    .await;
    central.disconnect(cam.into_inner()).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use fx_proto::ble::fuji_characteristics as ch;
    use fx_transport::sim_ble::SimBle;

    const TOKEN: [u8; 4] = [1, 2, 3, 4];

    fn pairing() -> Pairing {
        Pairing::new(
            fx_transport::sim_ble::SIM_ADDRESS,
            fx_proto::ble_payload::PairingToken(TOKEN),
            "Test",
            "X-T200",
            "1.16",
            fx_transport::sim_ble::SIM_SSID,
            0,
        )
    }

    fn fix(lat: f64) -> Fix {
        Fix {
            latitude: lat,
            longitude: 77.59,
            altitude: 900,
            time: 1_790_000_000,
        }
    }

    async fn run(
        sim: &SimBle,
        for_: Duration,
        feed: impl FnOnce(&watch::Sender<Option<Fix>>) + Send,
    ) -> Vec<ShareEvent> {
        let (tx, mut rx) = watch::channel(None);
        feed(&tx);
        let mut events = Vec::new();
        let mut on = |e| events.push(e);
        let mut say = |_: &str| {};
        let r = tokio::time::timeout(
            for_,
            share_location(sim, &pairing(), &mut rx, &mut on, &mut say),
        )
        .await;
        assert!(r.is_err(), "sharing should run until stopped: {r:?}");
        drop(tx);
        events
    }

    #[tokio::test(start_paused = true)]
    async fn answers_a_request_and_keeps_the_link() {
        let mut sim = SimBle::paired_with(TOKEN);
        sim.asks_geotag = true;
        let events = run(&sim, Duration::from_secs(30), |tx| {
            tx.send_replace(Some(fix(12.97)));
        })
        .await;
        assert!(events.contains(&ShareEvent::Asked));
        assert!(events.contains(&ShareEvent::TimeSet));
        assert!(events.contains(&ShareEvent::Sent {
            fix: fix(12.97),
            asked: true
        }));
        let sent = sim.writes_to(ch::FUJI_GEOTAG_SET);
        assert_eq!(sent.len(), 1, "no resend within a minute");
        let g = GeoFix::decode(&sent[0]).unwrap();
        assert_eq!(g.lat_e7, 129_700_000);
        assert_eq!(g.altitude_m, 900);
        assert_eq!(g.time_utc, BleDateTime::from_unix_utc(1_790_000_000));
    }

    #[tokio::test(start_paused = true)]
    async fn sends_once_unprompted_then_refreshes() {
        let sim = SimBle::paired_with(TOKEN);
        let events = run(&sim, Duration::from_secs(80), |tx| {
            tx.send_replace(Some(fix(1.0)));
        })
        .await;
        assert!(!events.contains(&ShareEvent::Asked));
        // Unprompted at ~10 s, refreshed at ~70 s.
        assert_eq!(sim.writes_to(ch::FUJI_GEOTAG_SET).len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn no_fix_means_nothing_sent() {
        let mut sim = SimBle::paired_with(TOKEN);
        sim.asks_geotag = true;
        let events = run(&sim, Duration::from_secs(20), |_| {}).await;
        assert!(events.contains(&ShareEvent::Asked));
        assert!(sim.writes_to(ch::FUJI_GEOTAG_SET).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn an_owed_request_is_answered_when_a_fix_arrives() {
        let mut sim = SimBle::paired_with(TOKEN);
        sim.asks_geotag = true;
        let (tx, mut rx) = watch::channel(None);
        let mut events = Vec::new();
        let mut on = |e| events.push(e);
        let mut say = |_: &str| {};
        let p = pairing();
        let feeder = async {
            tokio::time::sleep(Duration::from_secs(3)).await;
            tx.send_replace(Some(fix(5.0)));
            tokio::time::sleep(Duration::from_secs(2)).await;
        };
        tokio::select! {
            _ = share_location(&sim, &p, &mut rx, &mut on, &mut say) => panic!("ended"),
            _ = feeder => {}
        }
        assert_eq!(sim.writes_to(ch::FUJI_GEOTAG_SET).len(), 1);
        assert!(events.contains(&ShareEvent::Sent {
            fix: fix(5.0),
            asked: true
        }));
    }
}
