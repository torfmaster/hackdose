use std::{
    cmp::{max, min},
    fmt::Debug,
    future::Future,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::time::{timeout, Instant};
use tracing::{debug, error, info, warn};

use crate::{
    actors::Regulator,
    config::{ModbusError, ModbusSlave},
};
use tokio_modbus::{client::Context, prelude::*, ExceptionCode};

mod marstek_registers {
    pub(super) const STATE: u16 = 0xa41a;
    pub(super) const FORCIBLE_CHARGE_WATTS: u16 = 0xa424;
    pub(super) const FORCIBLE_DISCHARGE_WATTS: u16 = 0xa425;
    pub(super) const RS485_CONTROL_MODE: u16 = 0xA410;
    /// In percent. Differs on third generation devices, which reject this register.
    pub(super) const CHARGE_LEVEL: u16 = 32104;

    pub(super) const STATE_CHARGE: u16 = 1;
    pub(super) const STATE_DISCHARGE: u16 = 2;
    pub(super) const RS485_ENABLED: u16 = 0x55aa;
}

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);

static NEXT_COMMAND_ID: AtomicUsize = AtomicUsize::new(1);

// The causes are only read through the Debug output in log messages
#[allow(dead_code)]
#[derive(Debug)]
enum CommandError {
    Connection(ModbusError),
    Rejected(ExceptionCode),
    Transport(String),
    Timeout,
}

/// Waits for the response to a single request, but no longer than `RESPONSE_TIMEOUT`.
async fn response<T, E: Debug>(
    request: impl Future<Output = Result<Result<T, ExceptionCode>, E>>,
) -> Result<T, CommandError> {
    match timeout(RESPONSE_TIMEOUT, request).await {
        Ok(Ok(Ok(value))) => Ok(value),
        Ok(Ok(Err(exception))) => Err(CommandError::Rejected(exception)),
        Ok(Err(e)) => Err(CommandError::Transport(format!("{:?}", e))),
        Err(_) => Err(CommandError::Timeout),
    }
}

async fn connect(slave: &ModbusSlave) -> Result<Context, CommandError> {
    timeout(RESPONSE_TIMEOUT, slave.connect())
        .await
        .map_err(|_| CommandError::Timeout)?
        .map_err(CommandError::Connection)
}

async fn read_charge_level(slave: &ModbusSlave) -> Option<u8> {
    let result = async {
        let mut ctx = connect(slave).await?;
        response(ctx.read_holding_registers(marstek_registers::CHARGE_LEVEL, 1)).await
    }
    .await;
    match result {
        Ok(values) => values
            .first()
            .and_then(|level| u8::try_from(*level).ok())
            .filter(|level| *level <= 100),
        Err(CommandError::Rejected(e)) => {
            debug!("Marstek does not support reading the charge level: {:?}", e);
            None
        }
        Err(e) => {
            warn!("Cannot read charge level of Marstek: {:?}", e);
            None
        }
    }
}

async fn execute_command(
    slave: &ModbusSlave,
    command: &str,
    power_register: u16,
    watts: usize,
    state: u16,
) -> Result<(), CommandError> {
    let mut ctx = connect(slave).await?;

    match response(ctx.read_holding_registers(marstek_registers::RS485_CONTROL_MODE, 1)).await {
        Ok(mode) if mode.first() == Some(&marstek_registers::RS485_ENABLED) => {
            debug!("{}: RS485 control mode is enabled", command)
        }
        Ok(mode) => {
            // Without this mode the battery confirms power commands but ignores them
            warn!(
                "{}: RS485 control mode is not enabled (register value {:04X?}), enabling it",
                command, mode
            );
            response(ctx.write_single_register(
                marstek_registers::RS485_CONTROL_MODE,
                marstek_registers::RS485_ENABLED,
            ))
            .await?;
        }
        Err(CommandError::Rejected(e)) => {
            warn!("{}: cannot read RS485 control mode: {:?}", command, e)
        }
        Err(e) => return Err(e),
    }

    response(ctx.write_single_register(power_register, watts as u16)).await?;
    response(ctx.write_single_register(marstek_registers::STATE, state)).await
}

/// Sends a command and waits for its completion, so that commands issued by the
/// control loop never overlap on the bus. Returns whether the battery confirmed it.
async fn send_command(
    slave: &ModbusSlave,
    name: &str,
    power_register: u16,
    watts: usize,
    state: u16,
) -> bool {
    let id = NEXT_COMMAND_ID.fetch_add(1, Ordering::Relaxed);
    let command = format!("Marstek command #{} ({} {}W)", id, name, watts);
    let start = Instant::now();

    match execute_command(slave, &command, power_register, watts, state).await {
        Ok(()) => {
            info!("{}: confirmed after {:?}", command, start.elapsed());
            true
        }
        Err(e) => {
            error!("{}: failed after {:?}: {:?}", command, start.elapsed(), e);
            false
        }
    }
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

        if send_command(
            &self.modbus_slave,
            "charge",
            marstek_registers::FORCIBLE_CHARGE_WATTS,
            target,
            marstek_registers::STATE_CHARGE,
        )
        .await
        {
            self.current_watts = target;
        }
    }

    fn power(&self) -> usize {
        self.current_watts as usize
    }

    async fn charge_level(&mut self) -> Option<u8> {
        read_charge_level(&self.modbus_slave).await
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

        if send_command(
            &self.modbus_slave,
            "discharge",
            marstek_registers::FORCIBLE_DISCHARGE_WATTS,
            target,
            marstek_registers::STATE_DISCHARGE,
        )
        .await
        {
            self.current_watts = target;
        }
    }

    fn power(&self) -> usize {
        self.current_watts as usize
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    async fn battery(answers: bool) -> ModbusSlave {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 12];
            let mut control_mode: u16 = 0x55bb;
            while socket.read_exact(&mut request).await.is_ok() {
                if !answers {
                    continue;
                }
                let register = u16::from_be_bytes([request[8], request[9]]);
                if request[7] == 3 {
                    let value = match register {
                        marstek_registers::CHARGE_LEVEL => 26,
                        _ => control_mode,
                    };
                    let mut reply = vec![request[0], request[1], 0, 0, 0, 5, request[6], 3, 2];
                    reply.extend(value.to_be_bytes());
                    socket.write_all(&reply).await.unwrap();
                    continue;
                }
                if register == marstek_registers::RS485_CONTROL_MODE {
                    control_mode = u16::from_be_bytes([request[10], request[11]]);
                }
                if control_mode == marstek_registers::RS485_ENABLED {
                    // Writes are confirmed by echoing the request
                    socket.write_all(&request).await.unwrap();
                }
            }
        });

        let config = format!(
            "slave_adress: 1\nmodbus_connection: !TCP\n  url: {}\n",
            address
        );
        serde_yaml::from_str(&config).unwrap()
    }

    async fn discharge_with_battery(answers: bool) -> MarstekDischarge {
        MarstekDischarge {
            modbus_slave: battery(answers).await,
            upper_limit_watts: 2500,
            current_watts: 0,
        }
    }

    #[tokio::test]
    async fn reads_charge_level_if_battery_answers() {
        assert_eq!(read_charge_level(&battery(true).await).await, Some(26));
        assert_eq!(read_charge_level(&battery(false).await).await, None);
    }

    #[tokio::test]
    async fn enables_control_mode_and_applies_confirmed_power() {
        let mut battery = discharge_with_battery(true).await;
        battery.change_power(500).await;
        assert_eq!(battery.power(), 500);
    }

    #[tokio::test]
    async fn keeps_power_if_battery_does_not_answer() {
        let mut battery = discharge_with_battery(false).await;
        battery.change_power(500).await;
        assert_eq!(battery.power(), 0);
    }
}
