//! HTTP requests for Blood, over the `reqwest` crate. Yours to edit.
use ::reqwest::{Client, Error, RequestBuilder};
use std::{collections::BTreeMap, sync::OnceLock, time::Duration};

pub struct Reply { pub status: u16, pub headers: BTreeMap<String, String>, pub body: Vec<u8> }

fn client() -> &'static Client {
    static C: OnceLock<Client> = OnceLock::new();
    C.get_or_init(|| Client::builder().timeout(Duration::from_secs(60)).build().expect("cannot start the HTTP client"))
}

async fn send(r: RequestBuilder) -> Result<Reply, Error> {
    let r = r.send().await?;
    let headers = r.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into())).collect();
    Ok(Reply { status: r.status().as_u16(), headers, body: r.bytes().await?.to_vec() })
}

/// The body of a page as text. A status of 400 or more is a failure.
pub async fn get_text(url: &str) -> Result<String, Error> { client().get(url).send().await?.error_for_status()?.text().await }
pub async fn get(url: &str) -> Result<Reply, Error> { send(client().get(url)).await }
pub async fn post_json(url: &str, json: String) -> Result<Reply, Error> {
    send(client().post(url).header("content-type", "application/json").body(json)).await
}
/// Any request: `method` is `GET`, `PUT` and so on.
pub async fn request(method: &str, url: &str, headers: BTreeMap<String, String>, body: Vec<u8>) -> Result<Reply, String> {
    let method = method.parse::<::reqwest::Method>().map_err(|e| e.to_string())?;
    let r = headers.iter().fold(client().request(method, url), |r, (k, v)| r.header(k, v));
    send(r.body(body)).await.map_err(|e| e.to_string())
}
