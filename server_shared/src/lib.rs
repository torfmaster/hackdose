use chrono::serde::{ts_milliseconds, ts_milliseconds_option};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct DataPoint {
    #[serde(with = "ts_milliseconds")]
    pub date: DateTime<Utc>,
    pub value: i32,
}

impl DataPoint {
    pub fn to_tuple(&self) -> (DateTime<Utc>, i32) {
        (self.date, self.value)
    }

    fn from_tuple(tuple: &(DateTime<Utc>, i32)) -> Self {
        DataPoint {
            date: tuple.0,
            value: tuple.1,
        }
    }
}

pub type PlotData = Vec<DataPoint>;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]

pub struct Range {
    #[serde(with = "ts_milliseconds")]
    pub from: DateTime<Utc>,
    #[serde(with = "ts_milliseconds")]
    pub to: DateTime<Utc>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActorRole {
    Producer,
    Consumer,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct ActorStatus {
    pub name: String,
    pub role: ActorRole,
    /// Power last set by the server, not a measurement
    pub power_watts: usize,
    pub max_power_watts: usize,
    pub active: bool,
    /// Only for actors with a storage which can report it
    #[serde(default)]
    pub charge_level_percent: Option<u8>,
    /// Until then the server waits for the last change to take effect
    #[serde(with = "ts_milliseconds_option")]
    pub busy_until: Option<DateTime<Utc>>,
}

/// Range of the grid power in which the actors are left unchanged
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hysteresis {
    pub lower_watts: i32,
    pub upper_watts: i32,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
pub struct ControlStatus {
    #[serde(default)]
    pub hysteresis: Option<Hysteresis>,
    /// Last meter reading handled by the control loop
    pub grid_power: Option<DataPoint>,
    pub actors: Vec<ActorStatus>,
}
