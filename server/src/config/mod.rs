use serde::{Deserialize, Serialize};
use tokio_modbus::{
    client::{rtu, tcp, Context},
    Slave,
};
use tokio_serial::SerialStream;

use crate::serial::{FrameLog, LoggingSerial};

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct TcpModbusConnectionData {
    url: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct RtuModbusConnectionData {
    ttys_location: String,
    baud_rate: u32,
    stop_bits: StopBits,
    parity: Parity,
    flow_control: FlowControl,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) enum StopBits {
    One,
    Two,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) enum Parity {
    Even,
    Odd,
    None,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) enum FlowControl {
    Software,
    Hardware,
    None,
}

#[derive(Serialize, Deserialize, Clone)]

pub(crate) struct ModbusSlave {
    slave_adress: u8,
    modbus_connection: ModbusConnection,
}
#[derive(Serialize, Deserialize, Clone)]
pub(crate) enum ModbusConnection {
    TCP(TcpModbusConnectionData),
    RTU(RtuModbusConnectionData),
}

#[derive(Debug)]
pub(crate) enum ModbusError {
    // The cause is only read through the Debug output in log messages
    ConnectionError(#[allow(dead_code)] String),
}

impl ModbusSlave {
    pub(crate) async fn connect(&self) -> Result<Context, ModbusError> {
        self.connect_with_frame_log(FrameLog::Debug).await
    }

    pub(crate) async fn connect_with_frame_log(
        &self,
        frame_log: FrameLog,
    ) -> Result<Context, ModbusError> {
        match &self.modbus_connection {
            ModbusConnection::TCP(config) => {
                let socket_addr = config.url.parse().unwrap();
                let slave = Slave(1);
                tcp::connect_slave(socket_addr, slave)
                    .await
                    .map_err(|e| ModbusError::ConnectionError(format!("{}: {}", config.url, e)))
            }
            ModbusConnection::RTU(config) => {
                let slave = Slave(1);

                let stop_bits = match config.stop_bits {
                    StopBits::One => tokio_serial::StopBits::One,
                    StopBits::Two => tokio_serial::StopBits::Two,
                };
                let parity = match &config.parity {
                    Parity::Even => tokio_serial::Parity::Even,
                    Parity::Odd => tokio_serial::Parity::Odd,
                    Parity::None => tokio_serial::Parity::None,
                };

                let flow_control = match &config.flow_control {
                    FlowControl::Software => tokio_serial::FlowControl::Software,
                    FlowControl::Hardware => tokio_serial::FlowControl::Hardware,
                    FlowControl::None => tokio_serial::FlowControl::None,
                };
                let builder = tokio_serial::new(config.ttys_location.clone(), config.baud_rate)
                    .stop_bits(stop_bits)
                    .flow_control(flow_control)
                    .parity(parity);
                let port = SerialStream::open(&builder).map_err(|e| {
                    ModbusError::ConnectionError(format!("{}: {}", config.ttys_location, e))
                })?;
                let port = LoggingSerial::new(port, config.ttys_location.clone(), frame_log);

                Ok(rtu::attach_slave(port, slave))
            }
        }
    }
}
