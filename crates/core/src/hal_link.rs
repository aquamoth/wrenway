//! The core's link to the HAL: connect, check the contract version, hand over every area, then
//! follow the observation stream. When the HAL goes away, wait for it and do it all again.

use std::{sync::Arc, time::Duration};

use futures_util::{StreamExt, stream::BoxStream};
use wrenway_hal::{CONTRACT_VERSION, Hal, HalError, Observation};

use crate::{
    configuration::Origin,
    engine::{Engine, Error},
    resources::BuiltInRadio,
};

/// Why the core won't work with a HAL. The core stops: a person has to install a matching HAL.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HalRefused {
    #[error("the HAL ({product}) speaks contract version {theirs}, and this core speaks only version {ours}")]
    ContractVersion { product: String, theirs: u32, ours: u32 },
}

/// Keeps the engine connected to `hal` for as long as the core runs. It returns only when the HAL
/// is refused.
///
/// While no HAL answers, it tries again every `retry`. That wait is the one timer the core takes
/// from its OS: with no HAL there is no HAL clock to ask, and it never tells the time of day.
pub async fn run(engine: Arc<Engine>, hal: Arc<dyn Hal>, retry: Duration) -> HalRefused {
    let mut said_waiting = false;
    loop {
        match connect(&engine, hal.clone()).await {
            Ok(observations) => {
                said_waiting = false;
                follow(&engine, observations).await;
                engine.disconnected().await;
                tracing::warn!("lost the HAL; waiting for it to come back");
            }
            Err(ConnectError::Refused(refused)) => return refused,
            Err(ConnectError::Failed(e)) => {
                if !said_waiting {
                    tracing::info!("waiting for the HAL: {e}");
                    said_waiting = true;
                }
                tokio::time::sleep(retry).await;
            }
        }
    }
}

enum ConnectError {
    Refused(HalRefused),
    Failed(Error),
}

/// The handshake and its version check, then the observation stream, then every area handed
/// over, once the HAL said whom it heard so far ([`Engine::connected`]). The stream is opened before
/// the hand-over, so nothing the HAL sees in between is lost.
async fn connect(engine: &Engine, hal: Arc<dyn Hal>) -> Result<BoxStream<'static, Observation>, ConnectError> {
    let handshake = hal.handshake().await.map_err(|e| ConnectError::Failed(e.into()))?;
    if handshake.contract_version != CONTRACT_VERSION {
        return Err(ConnectError::Refused(HalRefused::ContractVersion {
            product: handshake.product,
            theirs: handshake.contract_version,
            ours: CONTRACT_VERSION,
        }));
    }
    engine.handshake_says_live(handshake.live);
    engine.handshake_says_card(handshake.card);
    engine.handshake_says_plugins(handshake.plugins);
    if let Some(problem) = handshake.card {
        tracing::warn!(
            "the card the box runs from couldn't take its /var and its second slot ({problem:?}): nothing is kept after power off"
        );
    }
    let built_in = handshake
        .radio
        .then_some(BuiltInRadio { one_network: !handshake.setup_radio, fast_handover: handshake.fast_handover });
    if handshake.radio {
        tracing::info!(
            "the box's own radio serves {}, {}, {}",
            if handshake.setup_radio { "two networks at once" } else { "one network at a time" },
            if handshake.channel_survey { "on a channel it picks" } else { "on a fixed channel" },
            if handshake.fast_handover { "with fast handover" } else { "without fast handover" },
        );
    }
    if handshake.radio_unusable {
        tracing::info!("the box has a Wi-Fi card, but none that serves a Wi-Fi");
    }
    engine.handshake_has_radio(built_in);
    engine.handshake_says_wifi_unusable(handshake.radio_unusable);
    let observations = hal.observe().await.map_err(|e| ConnectError::Failed(e.into()))?;
    engine.is_on_box(Origin {
        id: handshake.box_id.clone(),
        model: handshake.model.clone(),
        ports: handshake.ports.clone(),
    });
    engine.connected(hal, handshake.ports.clone()).await.map_err(ConnectError::Failed)?;
    tracing::info!(
        "connected to the HAL ({}, contract version {}){}",
        handshake.product,
        handshake.contract_version,
        if handshake.live { "; the box runs live, from the install stick" } else { "" }
    );
    Ok(observations)
}

async fn follow(engine: &Engine, mut observations: BoxStream<'static, Observation>) {
    while let Some(observation) = observations.next().await {
        match engine.observed(observation).await {
            Ok(()) => {}
            // The HAL went away while the engine asked it something: start over.
            Err(Error::Hal(HalError::Unreachable(e))) => {
                tracing::warn!("the HAL stopped answering: {e}");
                return;
            }
            Err(e) => tracing::error!("an observation couldn't be handled: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{
        Lease,
        mock::{Call, MockHal},
    };

    use super::*;
    use crate::store::SqliteStore;

    #[tokio::test]
    async fn a_hal_of_another_contract_version_is_refused_and_handed_nothing() {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
        let mock = MockHal::new();
        mock.set_contract_version(CONTRACT_VERSION + 1);

        let refused = run(engine, mock.clone(), Duration::from_millis(10)).await;

        assert_eq!(
            refused,
            HalRefused::ContractVersion {
                product: "mock HAL".into(),
                theirs: CONTRACT_VERSION + 1,
                ours: CONTRACT_VERSION
            }
        );
        assert_eq!(mock.calls(), vec![Call::Handshake], "handed nothing after the handshake");
    }

    #[tokio::test]
    async fn a_hal_of_contract_version_8_from_before_the_setup_group_is_refused() {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
        let mock = MockHal::new();
        mock.set_contract_version(8);

        let refused = run(engine, mock.clone(), Duration::from_millis(10)).await;

        assert_eq!(
            refused,
            HalRefused::ContractVersion { product: "mock HAL".into(), theirs: 8, ours: CONTRACT_VERSION }
        );
        assert_eq!(mock.calls(), vec![Call::Handshake], "handed nothing after the handshake");
    }

    #[tokio::test]
    async fn what_the_hal_reports_reaches_the_engine() {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
        let mock = MockHal::new();
        let link = tokio::spawn(run(engine.clone(), mock.clone(), Duration::from_millis(10)));

        mock.report(Observation::lease(Lease {
            hardware_address: "02:00:00:00:00:01".into(),
            ip_address: "192.0.2.10".into(),
            hostname: Some("tablet".into()),
            granted: None,
            asked_again: false,
            client: None,
        }));

        for _ in 0..200 {
            if !engine.devices().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(engine.devices().unwrap()[0].spec.name, "tablet");
        link.abort();
    }
}
