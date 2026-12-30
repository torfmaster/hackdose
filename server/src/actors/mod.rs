use std::{
    cmp::{max, min},
    time::Instant,
};

use chrono::{DateTime, Duration, Utc};
use hackdose_server_shared::{ActorRole, ActorStatus, ControlStatus, DataPoint, Hysteresis};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc::Receiver, watch};

use crate::{
    actors::{
        ahoy_dtu::{AhoyConfiguration, AhoyDtu},
        ez1m::{EZ1MConfiguration, EZ1M},
        hs100::HS100Configuration,
        marstek::{MarstekCharge, MarstekConfiguration, MarstekDischarge},
        opendtu::{OpenDtu, OpenDtuConfiguration},
        rd6006::RD6006Config,
        tasmota::{TasmotaConfiguration, TasmotaSwitch},
    },
    Configuration,
};

use self::hs100::HS100Switch;

mod ahoy_dtu;
mod ez1m;
mod hs100;
mod marstek;
mod opendtu;
pub(crate) mod rd6006;
mod tasmota;

const CHARGE_LEVEL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct SwitchingActorConfiguration {
    actor: SwitchingActorType,
    time_until_effective_seconds: usize,
    power: usize,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct RegulatingActorConfiguration {
    actor: RegulatingActorType,
    time_until_effective_seconds: usize,
    max_power: usize,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) enum ActorConfiguration {
    Switching(SwitchingActorConfiguration),
    Regulating(RegulatingActorConfiguration),
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) enum SwitchingActorType {
    HS100(HS100Configuration),
    Tasmota(TasmotaConfiguration),
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) enum RegulatingActorType {
    Ahoy(AhoyConfiguration),
    OpenDtu(OpenDtuConfiguration),
    MarstekCharge(MarstekConfiguration),
    MarstekDischarge(MarstekConfiguration),
    EZ1M(EZ1MConfiguration),
    RD6006(RD6006Config),
}

pub(crate) struct ActorState {
    wait_until: Option<DateTime<Utc>>,
    time_until_effective_seconds: usize,
    special_state: ActorStateType,
}

impl ActorState {
    fn is_busy(&self) -> bool {
        self.wait_until > Some(Utc::now())
    }

    fn set_busy(&mut self) {
        self.wait_until = max(
            self.wait_until,
            Some(Utc::now() + Duration::seconds(self.time_until_effective_seconds as i64)),
        );
    }
}

/// Whether a meter reading was taken before the last change of any actor took
/// effect. Reacting to such a reading would correct the same deviation twice
/// and make the system swing.
fn is_change_pending(actors: &[ActorState], reading: DateTime<Utc>) -> bool {
    actors.iter().any(|actor| actor.wait_until > Some(reading))
}

enum ActorStateType {
    Switching(SwitchingActorState),
    Regulating(RegulatingActorState),
}
struct SwitchingActorState {
    switch: Box<dyn PowerSwitch + Send>,
    on: bool,
    power: usize,
}

struct RegulatingActorState {
    regulator: Box<dyn Regulator + Send>,
    max_power: usize,
}

impl ActorState {
    fn is_active(&self) -> bool {
        match &self.special_state {
            ActorStateType::Switching(switching_actor_state) => switching_actor_state.on,
            ActorStateType::Regulating(regulating_actor_state) => {
                regulating_actor_state.regulator.power() > 0
            }
        }
    }

    async fn turn_off(&mut self) {
        let dev = &mut self.special_state;
        match dev {
            ActorStateType::Switching(switching_actor_state) => {
                switching_actor_state.switch.off().await
            }
            ActorStateType::Regulating(regulating_actor_state) => {
                regulating_actor_state.regulator.change_power(0).await
            }
        }
    }

    async fn increase_effect_by(&mut self, power: isize) -> usize {
        if self.is_busy() {
            return 0;
        }
        match &mut self.special_state {
            ActorStateType::Switching(state) => {
                if state.power as isize > power {
                    return 0;
                }
                if state.on {
                    return 0;
                }

                state.switch.on().await;
                state.on = true;

                let power = state.power;
                self.set_busy();
                power
            }
            ActorStateType::Regulating(state) => {
                let remaining_potential =
                    state.max_power as isize - state.regulator.power() as isize;
                if remaining_potential <= 0 {
                    0
                } else {
                    state.regulator.change_power(power).await;
                    self.set_busy();
                    min(remaining_potential, power) as usize
                }
            }
        }
    }

    async fn reduce_effect_by(&mut self, power: usize) -> usize {
        if self.is_active() {
            match &mut self.special_state {
                ActorStateType::Switching(state) => {
                    state.switch.off().await;
                    state.on = false;
                    let power = state.power;
                    self.set_busy();
                    power
                }
                ActorStateType::Regulating(state) => {
                    let power_in_use = state.regulator.power();
                    state.regulator.change_power(-(power as isize)).await;
                    self.set_busy();
                    min(power_in_use, power)
                }
            }
        } else {
            0
        }
    }
}

#[async_trait::async_trait]
trait PowerSwitch {
    async fn on(&mut self);
    async fn off(&mut self);
}

#[async_trait::async_trait]
trait Regulator {
    async fn change_power(&mut self, power: isize);
    fn power(&self) -> usize;
    /// Reads the charge level in percent, if the device has a storage
    async fn charge_level(&mut self) -> Option<u8> {
        None
    }
}

impl ActorState {
    fn from_configuration(config: &ActorConfiguration) -> Self {
        match config {
            ActorConfiguration::Switching(switching_actor_configuration) => {
                match &switching_actor_configuration.actor {
                    SwitchingActorType::HS100(hs100_configuration) => {
                        let switch = Box::new(HS100Switch {
                            address: hs100_configuration.address.clone(),
                        });
                        ActorState {
                            time_until_effective_seconds: switching_actor_configuration
                                .time_until_effective_seconds,
                            wait_until: None,

                            special_state: ActorStateType::Switching(SwitchingActorState {
                                switch: switch,
                                on: false,
                                power: switching_actor_configuration.power,
                            }),
                        }
                    }

                    SwitchingActorType::Tasmota(tasmota_configuration) => {
                        let switch: Box<TasmotaSwitch> = Box::new(TasmotaSwitch {
                            url: tasmota_configuration.url.clone(),
                        });
                        ActorState {
                            time_until_effective_seconds: switching_actor_configuration
                                .time_until_effective_seconds,
                            wait_until: None,

                            special_state: ActorStateType::Switching(SwitchingActorState {
                                switch: switch,
                                on: false,
                                power: switching_actor_configuration.power,
                            }),
                        }
                    }
                }
            }
            ActorConfiguration::Regulating(regulating_actor_configuration) => {
                match &regulating_actor_configuration.actor {
                    RegulatingActorType::Ahoy(ahoy_configuration) => {
                        let regulator = Box::new(AhoyDtu {
                            url: ahoy_configuration.url.clone(),
                            upper_limit_watts: ahoy_configuration.upper_limit_watts,
                            inverter_no: ahoy_configuration.inverter_no,
                            current_watts: 0,
                        });
                        ActorState {
                            time_until_effective_seconds: regulating_actor_configuration
                                .time_until_effective_seconds,
                            wait_until: None,

                            special_state: ActorStateType::Regulating(RegulatingActorState {
                                regulator: regulator,
                                max_power: regulating_actor_configuration.max_power,
                            }),
                        }
                    }
                    RegulatingActorType::OpenDtu(open_dtu_configuration) => {
                        let regulator = Box::new(OpenDtu {
                            url: open_dtu_configuration.url.clone(),
                            upper_limit_watts: open_dtu_configuration.upper_limit_watts,
                            current_watts: 0,
                            serial: open_dtu_configuration.serial.clone(),
                            max_power: open_dtu_configuration.max_power,
                            password: open_dtu_configuration.password.clone(),
                        });
                        ActorState {
                            time_until_effective_seconds: regulating_actor_configuration
                                .time_until_effective_seconds,
                            wait_until: None,

                            special_state: ActorStateType::Regulating(RegulatingActorState {
                                regulator: regulator,
                                max_power: regulating_actor_configuration.max_power,
                            }),
                        }
                    }
                    RegulatingActorType::EZ1M(ez1m_configuration) => {
                        let regulator = Box::new(EZ1M {
                            url: ez1m_configuration.url.clone(),
                            upper_limit_watts: ez1m_configuration.upper_limit_watts,
                            current_watts: 0,
                        });
                        ActorState {
                            time_until_effective_seconds: regulating_actor_configuration
                                .time_until_effective_seconds,
                            wait_until: None,

                            special_state: ActorStateType::Regulating(RegulatingActorState {
                                regulator: regulator,
                                max_power: regulating_actor_configuration.max_power,
                            }),
                        }
                    }
                    RegulatingActorType::MarstekCharge(marstek_configuration) => {
                        let regulator = Box::new(MarstekCharge {
                            modbus_slave: marstek_configuration.modbus_slave.clone(),
                            upper_limit_watts: marstek_configuration.upper_limit_watts,
                            current_watts: 0,
                        });
                        ActorState {
                            time_until_effective_seconds: regulating_actor_configuration
                                .time_until_effective_seconds,
                            wait_until: None,

                            special_state: ActorStateType::Regulating(RegulatingActorState {
                                regulator: regulator,
                                max_power: regulating_actor_configuration.max_power,
                            }),
                        }
                    }
                    RegulatingActorType::MarstekDischarge(marstek_configuration) => {
                        let regulator = Box::new(MarstekDischarge {
                            modbus_slave: marstek_configuration.modbus_slave.clone(),
                            upper_limit_watts: marstek_configuration.upper_limit_watts,
                            current_watts: 0,
                        });
                        ActorState {
                            time_until_effective_seconds: regulating_actor_configuration
                                .time_until_effective_seconds,
                            wait_until: None,

                            special_state: ActorStateType::Regulating(RegulatingActorState {
                                regulator: regulator,
                                max_power: regulating_actor_configuration.max_power,
                            }),
                        }
                    }
                    RegulatingActorType::RD6006(rd6006_config) => {
                        rd6006_config.into_actor_state(regulating_actor_configuration)
                    }
                }
            }
        }
    }
}

enum SystemState {
    AllOff,
    Producing,
    Consuming(usize),
}

fn compute_system_state(producers: &[ActorState], consumers: &[ActorState]) -> SystemState {
    if producers.iter().any(|p| p.is_active()) {
        SystemState::Producing
    } else if consumers.iter().any(|p| p.is_active()) {
        let total_power = consumers
            .iter()
            .map(|c| match &c.special_state {
                ActorStateType::Switching(switching_actor_state) => {
                    if switching_actor_state.on {
                        switching_actor_state.power
                    } else {
                        0
                    }
                }
                ActorStateType::Regulating(regulating_actor_state) => {
                    regulating_actor_state.regulator.power()
                }
            })
            .sum();
        SystemState::Consuming(total_power)
    } else {
        SystemState::AllOff
    }
}

impl ActorConfiguration {
    fn name(&self) -> &'static str {
        match self {
            ActorConfiguration::Switching(switching) => match &switching.actor {
                SwitchingActorType::HS100(_) => "HS100",
                SwitchingActorType::Tasmota(_) => "Tasmota",
            },
            ActorConfiguration::Regulating(regulating) => match &regulating.actor {
                RegulatingActorType::Ahoy(_) => "Ahoy DTU",
                RegulatingActorType::OpenDtu(_) => "OpenDTU",
                RegulatingActorType::MarstekCharge(_) => "Marstek charge",
                RegulatingActorType::MarstekDischarge(_) => "Marstek discharge",
                RegulatingActorType::EZ1M(_) => "EZ1M",
                RegulatingActorType::RD6006(_) => "RD6006",
            },
        }
    }
}

impl ActorState {
    async fn charge_level(&mut self) -> Option<u8> {
        match &mut self.special_state {
            ActorStateType::Switching(_) => None,
            ActorStateType::Regulating(state) => state.regulator.charge_level().await,
        }
    }

    fn status(&self, name: &str, role: ActorRole, charge_level_percent: Option<u8>) -> ActorStatus {
        let (power_watts, max_power_watts) = match &self.special_state {
            ActorStateType::Switching(state) => {
                (if state.on { state.power } else { 0 }, state.power)
            }
            ActorStateType::Regulating(state) => (state.regulator.power(), state.max_power),
        };
        ActorStatus {
            name: name.to_string(),
            role,
            power_watts,
            max_power_watts,
            active: self.is_active(),
            charge_level_percent,
            busy_until: self.wait_until,
        }
    }
}

async fn read_charge_levels(actors: &mut [ActorState]) -> Vec<Option<u8>> {
    let mut levels = Vec::with_capacity(actors.len());
    for actor in actors {
        levels.push(actor.charge_level().await);
    }
    levels
}

fn control_status(
    config: &Configuration,
    producers: &[ActorState],
    consumers: &[ActorState],
    consumer_charge_levels: &[Option<u8>],
    grid_power: Option<DataPoint>,
) -> ControlStatus {
    let producers = config
        .actors
        .producers
        .iter()
        .zip(producers)
        .map(|(config, state)| state.status(config.name(), ActorRole::Producer, None));
    let consumers = config
        .actors
        .consumers
        .iter()
        .zip(consumers)
        .zip(consumer_charge_levels)
        .map(|((config, state), level)| state.status(config.name(), ActorRole::Consumer, *level));
    let actors = producers.chain(consumers).collect();
    ControlStatus {
        hysteresis: Some(Hysteresis {
            lower_watts: config.lower_limit as i32,
            upper_watts: config.upper_limit as i32,
        }),
        grid_power,
        actors,
    }
}

pub(crate) async fn control_actors(
    rx: &mut Receiver<(i32, DateTime<Utc>)>,
    config: &Configuration,
    status: watch::Sender<ControlStatus>,
) {
    let mut producers = config
        .actors
        .producers
        .iter()
        .map(|actor| ActorState::from_configuration(&actor))
        .collect::<Vec<_>>();

    let mut consumers = config
        .actors
        .consumers
        .iter()
        .map(|actor| ActorState::from_configuration(&actor))
        .collect::<Vec<_>>();

    let margin = (config.lower_limit + config.upper_limit) / 2;

    for dev in producers.iter_mut() {
        dev.turn_off().await;
    }

    for dev in consumers.iter_mut() {
        dev.turn_off().await;
    }

    let mut charge_levels = read_charge_levels(&mut consumers).await;
    let mut charge_levels_read = Instant::now();
    status.send_replace(control_status(
        config,
        &producers,
        &consumers,
        &charge_levels,
        None,
    ));

    while let Some((received, timestamp)) = rx.recv().await {
        let grid_power = DataPoint {
            date: timestamp,
            value: received,
        };
        if is_change_pending(&producers, timestamp) || is_change_pending(&consumers, timestamp) {
            status.send_modify(|status| status.grid_power = Some(grid_power));
            continue;
        }
        let system_state = compute_system_state(&producers, &consumers);
        let received = received as isize;

        // Skip events that are too old
        if timestamp > Utc::now() + Duration::seconds(5) {
            continue;
        }
        match system_state {
            SystemState::AllOff => {
                if received > config.upper_limit {
                    let mut difference_left = (received - margin) as isize;
                    for producer in producers.iter_mut() {
                        if difference_left <= 0 {
                            break;
                        }
                        let actual_effect =
                            producer.increase_effect_by(difference_left).await as isize;
                        difference_left -= actual_effect;
                    }
                }
                if received < config.lower_limit {
                    let mut difference_left = -(received - margin) as isize;
                    for consumer in consumers.iter_mut() {
                        if difference_left <= 0 {
                            break;
                        }
                        let actual_effect =
                            consumer.increase_effect_by(difference_left).await as isize;
                        difference_left -= actual_effect;
                    }
                }
            }
            SystemState::Producing => {
                if received < config.lower_limit {
                    let mut difference_left = -(received - margin) as isize;
                    for producer in producers.iter_mut().rev() {
                        if difference_left <= 0 {
                            break;
                        }
                        let actual_effect =
                            producer.reduce_effect_by(difference_left as usize).await as isize;
                        difference_left -= actual_effect;
                    }
                }

                if received > config.upper_limit {
                    let mut difference_left = (received - margin) as isize;
                    for producer in producers.iter_mut() {
                        if difference_left < 0 {
                            break;
                        }
                        let actual_effect =
                            producer.increase_effect_by(difference_left).await as isize;
                        difference_left -= actual_effect;
                    }
                }
            }
            SystemState::Consuming(power_consumption) => {
                if received > config.upper_limit {
                    let mut difference_left = received - margin;
                    for consumer in consumers.iter_mut().rev() {
                        if difference_left <= 0 {
                            break;
                        }

                        let actual_effect =
                            consumer.reduce_effect_by(difference_left as usize).await as isize;
                        difference_left -= actual_effect;
                    }
                }

                if received < config.lower_limit {
                    let mut difference_left = -(received - margin) as isize;
                    for consumer in consumers.iter_mut() {
                        let is_switching = match &consumer.special_state {
                            ActorStateType::Switching(_) => true,
                            ActorStateType::Regulating(_) => false,
                        };
                        if is_switching {
                            match &mut consumer.special_state {
                                ActorStateType::Switching(SwitchingActorState {
                                    switch,
                                    on,
                                    power,
                                }) => {
                                    if *power <= power_consumption && !*on {
                                        switch.on().await;
                                        *on = true;
                                        consumer.set_busy();
                                        break;
                                    }
                                }
                                ActorStateType::Regulating(_) => {
                                    unreachable!()
                                }
                            }
                        } else {
                            if difference_left <= 0 {
                                break;
                            }

                            let actual_effect =
                                consumer.increase_effect_by(difference_left).await as isize;
                            difference_left -= actual_effect;
                        }
                    }
                }
            }
        }

        // Reading in the control loop avoids collisions with commands on the bus
        if charge_levels_read.elapsed() >= CHARGE_LEVEL_INTERVAL {
            charge_levels = read_charge_levels(&mut consumers).await;
            charge_levels_read = Instant::now();
        }

        status.send_replace(control_status(
            config,
            &producers,
            &consumers,
            &charge_levels,
            Some(grid_power),
        ));
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn reports_status_of_configured_actors() {
        let config: Configuration = serde_yaml::from_str(
            "
actors:
  producers: []
  consumers:
    - !Switching
      actor: !Tasmota
        url: http://localhost
      time_until_effective_seconds: 5
      power: 200
power_measurement: !SmlSmartMeter
  ttys_location: /dev/null
  gpio_power_pin: 1
log_location: energy.log
lower_limit: -100
upper_limit: 50
",
        )
        .unwrap();
        let mut consumer = ActorState::from_configuration(&config.actors.consumers[0]);
        if let ActorStateType::Switching(state) = &mut consumer.special_state {
            state.on = true;
        }

        let status = control_status(&config, &[], &[consumer], &[Some(42)], None);

        assert_eq!(
            status.hysteresis,
            Some(Hysteresis {
                lower_watts: -100,
                upper_watts: 50,
            })
        );
        assert_eq!(
            status.actors,
            vec![ActorStatus {
                name: "Tasmota".to_string(),
                role: ActorRole::Consumer,
                power_watts: 200,
                max_power_watts: 200,
                active: true,
                charge_level_percent: Some(42),
                busy_until: None,
            }]
        );
    }

    struct TestRegulator(usize);

    #[async_trait::async_trait]
    impl Regulator for TestRegulator {
        async fn change_power(&mut self, power: isize) {
            self.0 = max(0, self.0 as isize + power) as usize;
        }

        fn power(&self) -> usize {
            self.0
        }
    }

    fn actor(watts: usize) -> ActorState {
        ActorState {
            wait_until: None,
            time_until_effective_seconds: 5,
            special_state: ActorStateType::Regulating(RegulatingActorState {
                regulator: Box::new(TestRegulator(watts)),
                max_power: 2500,
            }),
        }
    }

    #[tokio::test]
    async fn any_change_pauses_control_until_it_is_effective() {
        for is_increase in [true, false] {
            let mut actors = [actor(0), actor(1000)];
            let now = Utc::now();
            assert!(!is_change_pending(&actors, now));

            if is_increase {
                actors[1].increase_effect_by(200).await;
            } else {
                actors[1].reduce_effect_by(200).await;
            }

            assert!(is_change_pending(&actors, now + Duration::seconds(4)));
            assert!(!is_change_pending(&actors, now + Duration::seconds(6)));
        }
    }

    #[tokio::test]
    async fn reduction_reports_the_power_actually_reduced() {
        // Close to the maximum: the whole reduction is effective
        assert_eq!(actor(2400).reduce_effect_by(500).await, 500);
        // Only the power in use can be reduced
        assert_eq!(actor(100).reduce_effect_by(500).await, 100);
    }
}
