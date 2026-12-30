use gloo_net::http::Request;
use hackdose_server_shared::{ControlStatus, PlotData};

use crate::time::Span;

pub async fn fetch_power(span: Span) -> Result<PlotData, String> {
    let url = format!("/api/data_raw?from={}&to={}", span.from, span.to);
    let response = Request::get(&url).send().await.map_err(|e| e.to_string())?;
    if !response.ok() {
        return Err(format!("server answered with status {}", response.status()));
    }
    response.json().await.map_err(|e| e.to_string())
}

pub async fn fetch_actors() -> Result<ControlStatus, String> {
    let response = Request::get("/api/actors")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.ok() {
        return Err(format!("server answered with status {}", response.status()));
    }
    // Servers without this endpoint answer with the index page
    let is_json = response
        .headers()
        .get("content-type")
        .is_some_and(|t| t.starts_with("application/json"));
    if !is_json {
        return Err("this hackdose server is too old to report actors".to_string());
    }
    response.json().await.map_err(|e| e.to_string())
}
