use std::sync::Arc;

use hackdose_server_shared::{DataPoint, Hysteresis};
use leptos::{prelude::*, task::spawn_local};

use crate::{
    api::{fetch_actors, fetch_power},
    chart::PowerChart,
    energy::summarize,
    time::{format_duration, format_local, from_input, to_input, Span},
};

const HOUR: i64 = 3_600_000;
const PRESETS: [(&str, i64); 4] = [
    ("1 hour", HOUR),
    ("6 hours", 6 * HOUR),
    ("1 day", 24 * HOUR),
    ("1 week", 7 * 24 * HOUR),
];

fn format_energy(watt_hours: f64) -> String {
    if watt_hours.abs() < 1000.0 {
        format!("{watt_hours:.0} Wh")
    } else {
        format!("{:.2} kWh", watt_hours / 1000.0)
    }
}

#[component]
pub fn Monitoring() -> impl IntoView {
    let preset = RwSignal::new(HOUR);
    let loaded = RwSignal::new(Span::last(HOUR));
    let zoom = RwSignal::new(None::<Span>);
    let selection = RwSignal::new(None::<Span>);
    let points = RwSignal::new(Arc::new(Vec::<DataPoint>::new()));
    let error = RwSignal::new(None::<String>);
    let loading = RwSignal::new(false);
    let latest_request = StoredValue::new(0);

    let hysteresis = RwSignal::new(None::<Hysteresis>);
    spawn_local(async move {
        // The diagram is useful without it, e.g. with servers not providing it
        if let Ok(status) = fetch_actors().await {
            hysteresis.try_set(status.hysteresis);
        }
    });

    let load = move |millis: i64| {
        let span = Span::last(millis);
        latest_request.update_value(|id| *id += 1);
        let request = latest_request.get_value();
        loading.set(true);
        spawn_local(async move {
            let result = fetch_power(span).await;
            // Ignore answers which were overtaken by a newer request or another page
            if latest_request.try_get_value() != Some(request) {
                return;
            }
            loading.set(false);
            match result {
                Ok(data) => {
                    preset.set(millis);
                    points.set(Arc::new(data));
                    loaded.set(span);
                    zoom.set(None);
                    selection.set(None);
                    error.set(None);
                }
                Err(e) => error.set(Some(e)),
            }
        });
    };
    load(HOUR);

    let shown = Memo::new(move |_| zoom.get().unwrap_or(loaded.get()));
    let summarized = Memo::new(move |_| selection.get().unwrap_or(shown.get()));
    let summary = Memo::new(move |_| points.with(|p| summarize(p, summarized.get())));

    let select_boundary = move |value: String, is_start: bool| {
        if let Some(time) = from_input(&value) {
            let (current, limit) = (summarized.get_untracked(), shown.get_untracked());
            let time = time.clamp(limit.from, limit.to);
            selection.set(Some(if is_start {
                Span::new(time, current.to)
            } else {
                Span::new(current.from, time)
            }));
        }
    };

    let coverage = move || {
        let share = summary.get().covered_millis as f64 / summarized.get().millis().max(1) as f64;
        (share < 0.95).then(|| {
            view! {
                <p class="notice">
                    {format!(
                        "⚠ Meter readings cover only {:.0} % of this timeframe. The totals leave out the rest.",
                        share * 100.0,
                    )}
                </p>
            }
        })
    };

    view! {
        <h1>"Power at the grid connection"</h1>
        <div class="toolbar">
            <div class="group" role="group" aria-label="Timeframe">
                {PRESETS
                    .into_iter()
                    .map(|(label, millis)| {
                        view! {
                            <button
                                aria-pressed=move || (preset.get() == millis).to_string()
                                on:click=move |_| load(millis)
                            >
                                {label}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <button on:click=move |_| load(preset.get_untracked())>"Refresh"</button>
            <button
                disabled=move || selection.get().is_none()
                on:click=move |_| {
                    zoom.set(selection.get_untracked());
                    selection.set(None);
                }
            >
                "Zoom to selection"
            </button>
            <button
                disabled=move || zoom.get().is_none() && selection.get().is_none()
                on:click=move |_| {
                    zoom.set(None);
                    selection.set(None);
                }
            >
                "Reset"
            </button>
        </div>

        {move || {
            error
                .get()
                .map(|e| view! { <p class="notice" role="alert">{format!("⚠ Cannot load data: {e}")}</p> })
        }}

        <section class="card" class:loading=move || loading.get()>
            <div class="legend">
                <span class="key import">"Import from grid"</span>
                <span class="key export">"Export to grid"</span>
                {move || {
                    hysteresis
                        .get()
                        .map(|limits| {
                            view! {
                                <span class="key hysteresis">
                                    {format!(
                                        "Hysteresis ({} to {} W)",
                                        limits.lower_watts,
                                        limits.upper_watts,
                                    )}
                                </span>
                            }
                        })
                }}
                <span class="muted">"Drag to select a timeframe, click to clear it"</span>
            </div>
            <PowerChart points=points span=shown hysteresis=hysteresis selection=selection />
            {move || {
                (!loading.get() && points.with(|p| p.is_empty()))
                    .then(|| view! { <p class="muted">"No readings in this timeframe"</p> })
            }}
        </section>

        <section class="card">
            <h2>
                {move || if selection.get().is_some() { "Selected timeframe" } else { "Shown timeframe" }}
                <span class="muted">
                    {move || {
                        let span = summarized.get();
                        format!(
                            " {} – {} ({})",
                            format_local(span.from, "%a %d.%m. %H:%M"),
                            format_local(span.to, "%a %d.%m. %H:%M"),
                            format_duration(span.millis()),
                        )
                    }}
                </span>
            </h2>
            <div class="toolbar">
                <label>
                    "From "
                    <input
                        type="datetime-local"
                        step="1"
                        prop:value=move || to_input(summarized.get().from)
                        on:change=move |event| select_boundary(event_target_value(&event), true)
                    />
                </label>
                <label>
                    "To "
                    <input
                        type="datetime-local"
                        step="1"
                        prop:value=move || to_input(summarized.get().to)
                        on:change=move |event| select_boundary(event_target_value(&event), false)
                    />
                </label>
            </div>
            <dl class="tiles">
                <div>
                    <dt>
                        <span class="key import">"Consumed from grid"</span>
                    </dt>
                    <dd id="import">{move || format_energy(summary.get().import_wh)}</dd>
                </div>
                <div>
                    <dt>
                        <span class="key export">"Fed into grid"</span>
                    </dt>
                    <dd id="export">{move || format_energy(summary.get().export_wh)}</dd>
                </div>
                <div>
                    <dt>"Net consumption"</dt>
                    <dd id="net">{move || format_energy(summary.get().net_wh())}</dd>
                </div>
                <div>
                    <dt>"Average power"</dt>
                    <dd id="average">
                        {move || {
                            summary
                                .get()
                                .average_watts()
                                .map_or("–".to_string(), |watts| format!("{watts:.0} W"))
                        }}
                    </dd>
                </div>
            </dl>
            {coverage}
        </section>
    }
}
