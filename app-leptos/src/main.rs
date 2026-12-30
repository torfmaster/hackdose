mod actors;
mod api;
mod chart;
mod energy;
mod monitoring;
mod time;

use leptos::prelude::*;
use leptos_router::{
    components::{Route, Router, Routes, A},
    path,
};

use crate::{actors::Actors, monitoring::Monitoring};

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}

#[component]
fn App() -> impl IntoView {
    view! {
        <Router>
            <header>
                <strong>"Hackdose"</strong>
                <nav>
                    <A href="/" exact=true>
                        "Monitoring"
                    </A>
                    <A href="/actors">"Actors"</A>
                </nav>
            </header>
            <main>
                <Routes fallback=|| "Page not found">
                    <Route path=path!("/") view=Monitoring />
                    <Route path=path!("/actors") view=Actors />
                </Routes>
            </main>
        </Router>
    }
}
