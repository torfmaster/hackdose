use std::time::Duration;

use chrono::Utc;
use hackdose_server_shared::{ActorRole, ActorStatus, ControlStatus};
use leptos::{prelude::*, task::spawn_local};

use crate::{api::fetch_actors, time::format_local};

const REFRESH_INTERVAL: Duration = Duration::from_secs(2);
const STALE_AFTER_SECONDS: i64 = 30;

#[component]
pub fn Actors() -> impl IntoView {
    let status = RwSignal::new(None::<ControlStatus>);
    let error = RwSignal::new(None::<String>);
    let loading = StoredValue::new(false);

    let refresh = move || {
        // Do not pile up requests if the server is slow
        if loading.try_get_value() != Some(false) {
            return;
        }
        loading.set_value(true);
        spawn_local(async move {
            let result = fetch_actors().await;
            // The page may have been left in the meantime
            if loading.try_set_value(false).is_some() {
                return;
            }
            match result {
                Ok(new_status) => {
                    status.set(Some(new_status));
                    error.set(None);
                }
                Err(e) => error.set(Some(e)),
            }
        });
    };
    refresh();
    if let Ok(interval) = set_interval_with_handle(refresh, REFRESH_INTERVAL) {
        on_cleanup(move || interval.clear());
    }

    view! {
        <h1>"Actors"</h1>
        {move || {
            error
                .get()
                .map(|e| view! { <p class="notice" role="alert">{format!("⚠ Cannot load actors: {e}")}</p> })
        }}
        {move || match status.get() {
            Some(status) => view! { <Status status /> }.into_any(),
            None => ().into_any(),
        }}
    }
}

#[component]
fn Status(status: ControlStatus) -> impl IntoView {
    let meter = match status.grid_power {
        None => view! { <p class="notice">"⚠ No meter reading since the server was started"</p> }
            .into_any(),
        Some(reading) => {
            let direction = if reading.value < 0 {
                "export"
            } else {
                "import"
            };
            let age = (Utc::now() - reading.date).num_seconds();
            view! {
                <p>
                    "Grid: "
                    <strong>{format!("{} W", reading.value.abs())}</strong>
                    {format!(" {direction} ")}
                    <span class="muted">
                        {format!(
                            "at {}",
                            format_local(reading.date.timestamp_millis(), "%H:%M:%S"),
                        )}
                    </span>
                </p>
                {(age > STALE_AFTER_SECONDS)
                    .then(|| {
                        view! {
                            <p class="notice">
                                {format!("⚠ The last meter reading is {age} s old. Actors are not being controlled.")}
                            </p>
                        }
                    })}
            }
            .into_any()
        }
    };
    let by_role = |role: ActorRole| {
        status
            .actors
            .iter()
            .filter(|actor| actor.role == role)
            .cloned()
            .collect::<Vec<_>>()
    };
    let (producers, consumers) = (by_role(ActorRole::Producer), by_role(ActorRole::Consumer));

    view! {
        {meter}
        <ActorTable title="Producers" actors=producers />
        <ActorTable title="Consumers" actors=consumers />
        <p class="muted">
            "Power is the value last set by hackdose, not a measurement at the device."
        </p>
    }
}

#[component]
fn ActorTable(title: &'static str, actors: Vec<ActorStatus>) -> impl IntoView {
    let is_empty = actors.is_empty();
    let has_charge_level = actors.iter().any(|a| a.charge_level_percent.is_some());
    let rows = actors
        .into_iter()
        .map(|actor| {
            let waiting = actor
                .busy_until
                .map(|until| (until - Utc::now()).num_milliseconds())
                .filter(|millis| *millis > 0);
            let state = if actor.active { "● On" } else { "○ Off" };
            view! {
                <tr>
                    <td>{actor.name}</td>
                    <td>
                        <span class=if actor.active { "state on" } else { "state" }>{state}</span>
                        {waiting
                            .map(|millis| {
                                view! {
                                    <span class="muted">
                                        {format!(" waiting {} s for effect", millis / 1000 + 1)}
                                    </span>
                                }
                            })}
                    </td>
                    {has_charge_level
                        .then(|| {
                            view! {
                                <td class="number">
                                    {match actor.charge_level_percent {
                                        Some(level) => {
                                            view! {
                                                <meter min="0" max="100" value=level></meter>
                                                {format!("{level} %")}
                                            }
                                                .into_any()
                                        }
                                        None => "–".into_any(),
                                    }}
                                </td>
                            }
                        })}
                    <td class="number">
                        <meter min="0" max=actor.max_power_watts value=actor.power_watts></meter>
                        {format!("{} / {} W", actor.power_watts, actor.max_power_watts)}
                    </td>
                </tr>
            }
        })
        .collect_view();

    view! {
        <section class="card">
            <h2>{title}</h2>
            {if is_empty {
                view! { <p class="muted">"None configured"</p> }.into_any()
            } else {
                view! {
                    <table>
                        <thead>
                            <tr>
                                <th>"Actor"</th>
                                <th>"State"</th>
                                {has_charge_level
                                    .then(|| view! { <th class="number">"Charge level"</th> })}
                                <th class="number">"Power"</th>
                            </tr>
                        </thead>
                        <tbody>{rows}</tbody>
                    </table>
                }
                    .into_any()
            }}
        </section>
    }
}
