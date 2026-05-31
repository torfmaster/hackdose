use std::cmp::{max, min};

use serde::{Deserialize, Serialize};
use tokio::task;
use tracing::{debug, error};

use crate::{actors::Regulator, config::ModbusSlave};
use tokio_modbus::prelude::*;

mod marstek_registers {
    pub(super) const STATE: u16 = 0xa41a;
    pub(super) const FORCIBLE_CHARGE_WATTS: u16 = 0xa424;
    pub(super) const FORCIBLE_DISCHARGE_WATTS: u16 = 0xa425;
    pub(super) const RS485_CONTROL_MODE: u16 = 0xA410;

    pub(super) const STATE_CHARGE: u16 = 1;
    pub(super) const STATE_DISCHARGE: u16 = 2;
    pub(super) const RS485_ENABLED: u16 = 0x55aa;
}

#[derive(Serialize, Deserialize, Clone)]

pub(crate) struct MarstekConfiguration {
    pub(crate) modbus_slave: ModbusSlave,
    pub(crate) upper_limit_watts: usize,
}

pub(crate) struct MarstekCharge {
    pub(crate) modbus_slave: ModbusSlave,
    pub(crate) upper_limit_watts: usize,
    pub(crate) current_watts: usize,
}

#[async_trait::async_trait]
impl Regulator for MarstekCharge {
    async fn change_power(&mut self, power: isize) {
        debug!(
            "Change power of Marstek Charge by {} current power {}",
            power, self.current_watts
        );

        let target = power;

        let target = (target + self.current_watts as isize) as isize;
        let target = max(0, target) as usize;

        let target = min(target, self.upper_limit_watts);

        debug!("Setting Marstek Charge to power of {}", target);

        let slave = self.modbus_slave.clone();

        task::spawn(async move {
            let mut ctx = slave.connect().await.unwrap();

            let r = ctx
                .write_single_register(marstek_registers::FORCIBLE_CHARGE_WATTS, target as u16)
                .await;
            if let Err(e) = r {
                error!("Error while setting charge {:?}", e);
            }

            let r = ctx
                .write_single_register(marstek_registers::STATE, marstek_registers::STATE_CHARGE)
                .await;
            if let Err(e) = r {
                error!("Error while setting charge {:?}", e);
            }
        });

        self.current_watts = target;
    }

    fn power(&self) -> usize {
        self.current_watts as usize
    }
}

pub(crate) struct MarstekDischarge {
    pub(crate) modbus_slave: ModbusSlave,
    pub(crate) upper_limit_watts: usize,
    pub(crate) current_watts: usize,
}

#[async_trait::async_trait]
impl Regulator for MarstekDischarge {
    async fn change_power(&mut self, power: isize) {
        debug!(
            "Change power of Marstek Discharge by {} current power {}",
            power, self.current_watts
        );
        // Consumption (positive values) should be produced by the actor
        let target = power;

        let target = target + self.current_watts as isize;
        let target = max(0, target) as usize;

        let target = min(target, self.upper_limit_watts);

        debug!("Setting Marstek Discharge to power of {}", target);

        self.current_watts = target;

        let modbus_slave = self.modbus_slave.clone();

        task::spawn(async move {
            let mut ctx = modbus_slave.connect().await.unwrap();
            let r = ctx
                .write_single_register(marstek_registers::FORCIBLE_DISCHARGE_WATTS, target as u16)
                .await;
            if let Err(e) = r {
                error!("Error while setting charge {:?}", e);
            }
            let r = ctx
                .write_single_register(marstek_registers::STATE, marstek_registers::STATE_DISCHARGE)
                .await;
            if let Err(e) = r {
                error!("Error triggering discharge setting charge {:?}", e);
            }
        });
    }

    fn power(&self) -> usize {
        self.current_watts as usize
    }
}
