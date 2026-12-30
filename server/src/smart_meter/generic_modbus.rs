use std::time::Duration;

use chrono::{DateTime, Utc};
use hackdose_server_shared::DataPoint;
use tokio::{
    sync::mpsc::Sender,
    time::{sleep, timeout, Instant},
};
use tokio_modbus::client::Reader;
use tracing::{debug, error, info};

use crate::{data::EnergyData, serial::FrameLog, smart_meter::GenericModbusCounterSlaveData};

// Without a pause, retries would block the runtime if the serial port is missing
const RETRY_DELAY: Duration = Duration::from_secs(1);
const CONNECTION_ERROR_LOG_INTERVAL: Duration = Duration::from_secs(60);

pub(crate) fn spawn_modbus_producer(
    config: &GenericModbusCounterSlaveData,
    tx: &mut Sender<(i32, DateTime<Utc>)>,

    mut energy_data: EnergyData,
) {
    let con = config.clone();

    let cloned_tx = tx.clone();

    tokio::spawn(async move {
        let mut connection_error_logged: Option<Instant> = None;
        loop {
            loop {
                let ctx = con
                    .modbus_slave
                    .connect_with_frame_log(FrameLog::Trace)
                    .await;
                if let Err(e) = &ctx {
                    if connection_error_logged
                        .map_or(true, |t| t.elapsed() >= CONNECTION_ERROR_LOG_INTERVAL)
                    {
                        error!("Cannot connect to smart meter: {:?}", e);
                        connection_error_logged = Some(Instant::now());
                    }
                    sleep(RETRY_DELAY).await;
                }
                if let Ok(mut ctx) = ctx {
                    if connection_error_logged.take().is_some() {
                        info!("Connection to smart meter restored");
                    }
                    let date = Utc::now();

                    let v = timeout(
                        Duration::from_secs(5),
                        ctx.read_holding_registers(con.register, 1),
                    )
                    .await;
                    if let Ok(Ok(Ok(v))) = v {
                        match v.first() {
                            Some(v) => {
                                debug!("Received energy value {}", (*v as i16));
                                let v = (*v as i16) as i32;

                                let data = DataPoint { date, value: v };
                                energy_data.put(data).await;
                                energy_data.log_data(data).await;
                                let _ = cloned_tx.send((v, date)).await;
                            }
                            None => (),
                        }
                    } else {
                        error!("Error while receiving energy values {:?}", v);
                        sleep(RETRY_DELAY).await;
                        break;
                    }
                    sleep(Duration::from_millis(con.poll_intervall_millis as u64)).await;
                }
            }
        }
    });
}
