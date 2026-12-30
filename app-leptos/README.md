# Hackdose app with leptos (proof of concept)

- **Monitoring:** power at the grid connection. Drag across the diagram to select
  a timeframe and see the energy imported and exported in it. The grey area is
  the hysteresis currently configured in the server.
- **Actors:** state of the configured producers and consumers. Needs a server
  with the `/api/actors` endpoint.

Energy is integrated from the meter readings. Gaps of more than five minutes
between two readings are left out.

## Run

    rustup target add wasm32-unknown-unknown
    trunk serve

This opens the app on <http://localhost:8090> and forwards `/api` to a
hackdose server on port 8080 (see `Trunk.toml`).

## Test

    cargo test
