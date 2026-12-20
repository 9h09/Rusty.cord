//! API REST : client, rate limits, routes.

mod client;
pub(crate) mod ratelimit;
pub mod routes;

pub use client::{parse_webhook_url, Http, Request, API_BASE};
pub use reqwest::Method;
