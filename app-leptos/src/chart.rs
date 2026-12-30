use std::sync::Arc;

use hackdose_server_shared::{DataPoint, Hysteresis};
use leptos::{ev, html, prelude::*};
use web_sys::PointerEvent;

use crate::{
    energy::{downsample, nearest, visible},
    time::{format_local, time_ticks, Span},
};

const HEIGHT: f64 = 380.0;
const LEFT: f64 = 64.0;
const RIGHT: f64 = 12.0;
const TOP: f64 = 12.0;
const BOTTOM: f64 = 28.0;
/// Shorter drags are treated as a click, which clears the selection
const MIN_DRAG_PIXELS: f64 = 5.0;

/// Maps time and power to pixels
#[derive(Clone, Copy, PartialEq)]
struct Scale {
    span: Span,
    width: f64,
    min: f64,
    max: f64,
    step: f64,
}

impl Scale {
    fn new(points: &[DataPoint], hysteresis: Option<Hysteresis>, span: Span, width: f64) -> Self {
        let limits = hysteresis.map(|h| [h.lower_watts, h.upper_watts]);
        let values = || {
            let points = points.iter().map(|p| p.value);
            points.chain(limits.into_iter().flatten()).map(f64::from)
        };
        let min = values().fold(0.0, f64::min);
        let max = values().fold(0.0, f64::max);
        let raw_step = ((max - min) / 5.0).max(10.0);
        let magnitude = 10f64.powf(raw_step.log10().floor());
        let step = [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .map(|factor| factor * magnitude)
            .find(|step| *step >= raw_step)
            .unwrap_or(raw_step);
        Scale {
            span,
            width,
            min: (min / step).floor() * step,
            max: ((max / step).ceil() * step).max(step),
            step,
        }
    }

    fn plot_width(&self) -> f64 {
        (self.width - LEFT - RIGHT).max(1.0)
    }

    fn x(&self, time: i64) -> f64 {
        LEFT + (time - self.span.from) as f64 / self.span.millis().max(1) as f64 * self.plot_width()
    }

    fn y(&self, watts: f64) -> f64 {
        TOP + (self.max - watts) / (self.max - self.min) * (HEIGHT - TOP - BOTTOM)
    }

    fn time(&self, x: f64) -> i64 {
        let share = ((x - LEFT) / self.plot_width()).clamp(0.0, 1.0);
        self.span.from + (share * self.span.millis() as f64) as i64
    }

    fn power_ticks(&self) -> Vec<f64> {
        let count = ((self.max - self.min) / self.step).round() as usize;
        (0..=count)
            .map(|i| self.min + i as f64 * self.step)
            .collect()
    }
}

/// Paths of the line and of the area between the line and zero
fn paths(points: &[DataPoint], scale: Scale) -> (String, String) {
    let zero = scale.y(0.0);
    let (mut line, mut area) = (String::new(), String::new());
    for part in downsample(points, scale.span, scale.plot_width() as usize) {
        let coordinates: Vec<String> = part
            .iter()
            .map(|p| {
                let (x, y) = (scale.x(p.date.timestamp_millis()), scale.y(p.value as f64));
                format!("{x:.1},{y:.1}")
            })
            .collect();
        if let (Some(first), Some(last)) = (part.first(), part.last()) {
            let joined = coordinates.join("L");
            line += &format!("M{joined}");
            area += &format!(
                "M{:.1},{zero:.1}L{joined}L{:.1},{zero:.1}Z",
                scale.x(first.date.timestamp_millis()),
                scale.x(last.date.timestamp_millis()),
            );
        }
    }
    (line, area)
}

#[component]
pub fn PowerChart(
    #[prop(into)] points: Signal<Arc<Vec<DataPoint>>>,
    #[prop(into)] span: Signal<Span>,
    #[prop(into)] hysteresis: Signal<Option<Hysteresis>>,
    selection: RwSignal<Option<Span>>,
) -> impl IntoView {
    let container = NodeRef::<html::Div>::new();
    let width = RwSignal::new(800.0);
    let measure = move || {
        if let Some(element) = container.get_untracked() {
            width.set((element.client_width() as f64).max(200.0));
        }
    };
    Effect::new(move |_| {
        container.track();
        measure();
    });
    let resize = window_event_listener(ev::resize, move |_| measure());
    on_cleanup(move || resize.remove());

    let scale = Memo::new(move |_| {
        points.with(|p| {
            Scale::new(
                visible(p, span.get()),
                hysteresis.get(),
                span.get(),
                width.get(),
            )
        })
    });
    let drawn =
        Memo::new(move |_| points.with(|p| paths(visible(p, scale.get().span), scale.get())));

    // X coordinate at which the current drag started
    let drag_start = RwSignal::new(None::<f64>);
    let hover = RwSignal::new(None::<DataPoint>);

    let pointer_x = move |event: &PointerEvent| {
        container.get_untracked().map_or(0.0, |element| {
            event.client_x() as f64 - element.get_bounding_client_rect().left()
        })
    };
    let on_down = move |event: PointerEvent| {
        if event.button() != 0 {
            return;
        }
        if let Some(element) = container.get_untracked() {
            // Keeps the drag going when the pointer leaves the diagram
            let _ = element.set_pointer_capture(event.pointer_id());
        }
        drag_start.set(Some(pointer_x(&event)));
    };
    let on_move = move |event: PointerEvent| {
        let x = pointer_x(&event);
        let scale = scale.get_untracked();
        hover.set(points.with_untracked(|p| {
            nearest(visible(p, scale.span), scale.time(x))
                .filter(|p| {
                    let time = p.date.timestamp_millis();
                    (scale.span.from..=scale.span.to).contains(&time)
                })
                .copied()
        }));
        if let Some(start) = drag_start.get_untracked() {
            if (x - start).abs() >= MIN_DRAG_PIXELS {
                selection.set(Some(Span::new(scale.time(start), scale.time(x))));
            }
        }
    };
    let on_up = move |event: PointerEvent| {
        if let Some(start) = drag_start.get_untracked() {
            if (pointer_x(&event) - start).abs() < MIN_DRAG_PIXELS {
                selection.set(None);
            }
        }
        drag_start.set(None);
    };

    let grid = move || {
        let scale = scale.get();
        let horizontal = scale
            .power_ticks()
            .into_iter()
            .map(|watts| {
                let y = scale.y(watts);
                view! {
                    <line
                        class=if watts.abs() < 0.5 { "baseline" } else { "gridline" }
                        x1=LEFT
                        x2=scale.width - RIGHT
                        y1=y
                        y2=y
                    />
                    <text class="tick" x=LEFT - 8.0 y=y + 4.0 text-anchor="end">
                        {format!("{watts:.0} W")}
                    </text>
                }
            })
            .collect_view();
        let format = if scale.span.millis() < 10 * 60_000 {
            "%H:%M:%S"
        } else if scale.span.millis() <= 36 * 3_600_000 {
            "%H:%M"
        } else {
            "%a %d. %H:%M"
        };
        let vertical = time_ticks(scale.span, (scale.plot_width() / 110.0) as usize)
            .into_iter()
            .map(|time| {
                view! {
                    <text class="tick" x=scale.x(time) y=HEIGHT - 8.0 text-anchor="middle">
                        {format_local(time, format)}
                    </text>
                }
            })
            .collect_view();
        (horizontal, vertical)
    };

    let hysteresis_area = move || {
        let scale = scale.get();
        hysteresis.get().map(|limits| {
            let top = scale.y(limits.upper_watts as f64);
            view! {
                <rect
                    class="hysteresis"
                    x=LEFT
                    y=top
                    width=scale.plot_width()
                    height=(scale.y(limits.lower_watts as f64) - top).max(0.0)
                />
            }
        })
    };

    let selected_area = move || {
        let scale = scale.get();
        selection.get().map(|selected| {
            let from = scale.x(selected.from).clamp(LEFT, scale.width - RIGHT);
            let to = scale.x(selected.to).clamp(LEFT, scale.width - RIGHT);
            view! {
                <rect
                    class="selection"
                    x=from
                    y=TOP
                    width=to - from
                    height=HEIGHT - TOP - BOTTOM
                />
            }
        })
    };

    let crosshair = move || {
        let scale = scale.get();
        hover.get().map(|point| {
            let x = scale.x(point.date.timestamp_millis());
            view! {
                <line class="crosshair" x1=x x2=x y1=TOP y2=HEIGHT - BOTTOM />
                <circle class="marker" cx=x cy=scale.y(point.value as f64) r=4 />
            }
        })
    };

    let tooltip =
        move || {
            let scale = scale.get();
            hover.get().map(|point| {
            let x = scale.x(point.date.timestamp_millis());
            // Flip to the left of the crosshair in the right half
            let shift = if x > scale.width / 2.0 { "calc(-100% - 12px)" } else { "12px" };
            let direction = if point.value < 0 { "export" } else { "import" };
            view! {
                <div class="tooltip" style=format!("left:{x:.0}px;transform:translateX({shift})")>
                    <strong>{format!("{} W", point.value.abs())}</strong>
                    " "
                    {direction}
                    <div class="muted">
                        {format_local(point.date.timestamp_millis(), "%a %d.%m. %H:%M:%S")}
                    </div>
                </div>
            }
        })
        };

    view! {
        <div
            class="chart"
            node_ref=container
            on:pointerdown=on_down
            on:pointermove=on_move
            on:pointerup=on_up
            on:pointercancel=move |_| drag_start.set(None)
            on:pointerleave=move |_| hover.set(None)
        >
            <svg
                width=move || width.get()
                height=HEIGHT
                role="img"
                aria-label="Power at the grid connection over time"
            >
                <defs>
                    <clipPath id="above">
                        <rect
                            x=LEFT
                            y=TOP
                            width=move || scale.get().plot_width()
                            height=move || scale.get().y(0.0) - TOP
                        />
                    </clipPath>
                    <clipPath id="below">
                        <rect
                            x=LEFT
                            y=move || scale.get().y(0.0)
                            width=move || scale.get().plot_width()
                            height=move || HEIGHT - BOTTOM - scale.get().y(0.0)
                        />
                    </clipPath>
                </defs>
                {hysteresis_area}
                {selected_area}
                {grid}
                <g class="import" clip-path="url(#above)">
                    <path class="area" d=move || drawn.get().1 />
                    <path class="line" d=move || drawn.get().0 />
                </g>
                <g class="export" clip-path="url(#below)">
                    <path class="area" d=move || drawn.get().1 />
                    <path class="line" d=move || drawn.get().0 />
                </g>
                {crosshair}
            </svg>
            {tooltip}
        </div>
    }
}
