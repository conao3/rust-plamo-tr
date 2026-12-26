use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderValue, RETRY_AFTER};
use reqwest::{StatusCode, redirect};
use serde::{Deserialize, Serialize};

use crate::lang::Direction;

const TRANSLATE_URL: &str = "https://api.translate.preferredai.jp/translate-stream";
const TOKEN_URL: &str = "https://securetoken.googleapis.com/v1/token";
const SITE_ORIGIN: &str = "https://translate.preferredai.jp";
const ATTEMPTS: u32 = 4;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Auth {
    api_key: String,
    refresh_token: String,
}

impl Auth {
    pub fn load(path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)
            .map_err(|error| anyhow::anyhow!("failed to read the auth file ({})", error.kind()))?;
        let auth: Self = serde_json::from_str(&content).map_err(|_| {
            anyhow::anyhow!("the auth file must contain apiKey and refreshToken strings")
        })?;
        if auth.api_key.trim().is_empty() || auth.refresh_token.trim().is_empty() {
            bail!("apiKey and refreshToken must not be empty");
        }
        Ok(auth)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Plain,
    Html,
}

impl Format {
    fn as_str(self) -> &'static str {
        match self {
            Format::Plain => "plain",
            Format::Html => "html",
        }
    }
}

pub struct Options<'a> {
    pub direction: &'a Direction,
    pub format: Format,
    pub writing_style: Option<&'a str>,
}

#[derive(Deserialize)]
struct TokenResponse {
    id_token: String,
    expires_in: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TranslateRequest<'a> {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    burst: bool,
    format: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_language: Option<&'a str>,
    source_text: &'a [&'a str],
    stream: bool,
    target_language: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    writing_style: Option<&'a str>,
}

#[derive(Deserialize)]
struct Event {
    results: Vec<Chunk>,
}

#[derive(Deserialize)]
struct Chunk {
    index: usize,
    text: String,
}

/// An error answered by PLaMo Translate or its token endpoint.
#[derive(Debug)]
pub struct ServiceError(pub String);

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ServiceError {}

struct IdToken {
    value: String,
    expires_at: Instant,
}

struct Endpoints {
    token: String,
    translate: String,
}

pub struct Translator {
    client: Client,
    auth: Auth,
    id_token: Mutex<IdToken>,
    endpoints: Endpoints,
    timeout: Duration,
}

fn client_builder() -> reqwest::blocking::ClientBuilder {
    Client::builder()
        // Never follow a redirect carrying auth or translation data.
        .redirect(redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
}

impl Translator {
    pub fn sign_in(auth: &Auth) -> Result<Self> {
        Self::sign_in_with(
            client_builder().build()?,
            auth,
            Endpoints {
                token: TOKEN_URL.into(),
                translate: TRANSLATE_URL.into(),
            },
            REQUEST_TIMEOUT,
        )
    }

    fn sign_in_with(
        client: Client,
        auth: &Auth,
        endpoints: Endpoints,
        timeout: Duration,
    ) -> Result<Self> {
        let id_token = refresh(&client, auth, &endpoints.token, timeout)?;
        Ok(Self {
            client,
            auth: auth.clone(),
            id_token: Mutex::new(id_token),
            endpoints,
            timeout,
        })
    }

    fn id_token(&self) -> Result<String> {
        let mut id_token = self
            .id_token
            .lock()
            .map_err(|_| anyhow::anyhow!("the ID token lock is unavailable"))?;
        if id_token
            .expires_at
            .saturating_duration_since(Instant::now())
            <= Duration::from_secs(60)
        {
            *id_token = refresh(
                &self.client,
                &self.auth,
                &self.endpoints.token,
                self.timeout,
            )?;
        }
        Ok(id_token.value.clone())
    }

    fn send(&self, request: &TranslateRequest) -> Result<Response> {
        for attempt in 1..=ATTEMPTS {
            let sent = self
                .client
                .post(&self.endpoints.translate)
                // The timeout of a blocking client restarts on every read of
                // the body. The timeout of a request covers the whole stream.
                .timeout(self.timeout)
                .bearer_auth(self.id_token()?)
                .header("Accept", "text/event-stream")
                .header("X-App-Source", "browser-extension")
                .header("X-Plamo-User-Agent", "chrome_extension")
                .json(request)
                .send();
            let fallback_delay = Duration::from_secs(5 * u64::from(attempt));
            let delay = match sent {
                Ok(response) if response.status().is_success() => return Ok(response),
                Ok(response) => {
                    let status = response.status();
                    let delay =
                        retry_delay(status, response.headers().get(RETRY_AFTER), fallback_delay);
                    match delay {
                        Some(delay) if attempt < ATTEMPTS => delay,
                        _ => return Err(translation_status_error(status)),
                    }
                }
                // A connection failure can be retried. A timeout after sending may
                // already have consumed quota, so don't resend the request.
                Err(error) if error.is_connect() && attempt < ATTEMPTS => fallback_delay,
                Err(error) => return Err(transport_error("PLaMo Translate", &error)),
            };
            std::thread::sleep(delay);
        }
        unreachable!()
    }

    /// Translate `texts` in one request, calling `on_chunk` with the index of
    /// the text and the next piece of its translation as they arrive. Empty
    /// batches do not make a request; individual texts must not be blank.
    ///
    /// If reading the stream fails, callbacks may already have received partial
    /// translations. The request is not replayed after streaming starts.
    pub fn translate_stream(
        &self,
        texts: &[&str],
        options: &Options,
        mut on_chunk: impl FnMut(usize, &str) -> Result<()>,
    ) -> Result<()> {
        if texts.is_empty() {
            return Ok(());
        }
        if let Some(index) = texts.iter().position(|text| text.trim().is_empty()) {
            bail!("text at index {index} is empty");
        }
        let request = TranslateRequest {
            burst: texts.len() > 1,
            format: options.format.as_str(),
            source_language: options.direction.source,
            source_text: texts,
            stream: true,
            target_language: options.direction.target,
            writing_style: options.writing_style,
        };
        read_stream(
            BufReader::new(self.send(&request)?),
            texts.len(),
            &mut on_chunk,
        )
    }

    /// Translate `texts` in one request and return the translations in order.
    pub fn translate_batch(&self, texts: &[&str], options: &Options) -> Result<Vec<String>> {
        let mut translations = vec![String::new(); texts.len()];
        self.translate_stream(texts, options, |index, text| {
            translations[index].push_str(text);
            Ok(())
        })?;
        Ok(translations)
    }
}

fn retry_delay(
    status: StatusCode,
    retry_after: Option<&HeaderValue>,
    fallback: Duration,
) -> Option<Duration> {
    if !matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504) {
        return None;
    }
    let delay = match retry_after {
        Some(value) => {
            let value = value.to_str().ok()?.trim();
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                // An unsupported or malformed value must not trigger an early retry.
                return None;
            }
            Duration::from_secs(value.parse().ok()?)
        }
        None => fallback,
    };
    (delay <= MAX_RETRY_DELAY).then_some(delay)
}

fn service_error(message: impl Into<String>) -> anyhow::Error {
    ServiceError(message.into()).into()
}

fn translation_status_error(status: StatusCode) -> anyhow::Error {
    let hint = match status.as_u16() {
        401 | 403 => " (request not authorized)",
        429 => " (rate limited; try again later)",
        _ => "",
    };
    service_error(format!(
        "PLaMo Translate returned HTTP {}{hint}",
        status.as_u16()
    ))
}

fn transport_error(endpoint: &str, error: &reqwest::Error) -> anyhow::Error {
    // Neither the error URL nor its sources are safe to print: the token
    // endpoint URL carries the API key, and a server can echo request data.
    let detail = if error.is_timeout() {
        "request timed out"
    } else if error.is_connect() {
        "could not connect"
    } else {
        "request failed"
    };
    anyhow::anyhow!("{endpoint}: {detail}")
}

fn refresh(client: &Client, auth: &Auth, url: &str, timeout: Duration) -> Result<IdToken> {
    let response = client
        .post(url)
        .timeout(timeout)
        .query(&[("key", &auth.api_key)])
        .header("origin", SITE_ORIGIN)
        .header("referer", format!("{SITE_ORIGIN}/"))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &auth.refresh_token),
        ])
        .send()
        .map_err(|error| transport_error("token endpoint", &error))?;
    let status = response.status();
    if !status.is_success() {
        let hint = match status.as_u16() {
            400 | 401 | 403 => ": sign in again and update the auth file",
            429 => " (rate limited; try again later)",
            _ => "",
        };
        return Err(service_error(format!(
            "token refresh failed (HTTP {}){hint}",
            status.as_u16(),
        )));
    }
    // Read the body before parsing it: `Response::json` reports an interrupted
    // body and malformed JSON as the same kind of error.
    let body = response
        .bytes()
        .map_err(|error| transport_error("token endpoint", &error))?;
    let token: TokenResponse = serde_json::from_slice(&body)
        .map_err(|_| service_error("invalid response from the token endpoint"))?;
    let expires_at = token
        .expires_in
        .parse::<u64>()
        .ok()
        .filter(|seconds| *seconds != 0)
        .and_then(|seconds| Instant::now().checked_add(Duration::from_secs(seconds)))
        .ok_or_else(|| service_error("invalid token lifetime from the token endpoint"))?;
    if token.id_token.is_empty() || HeaderValue::from_str(&token.id_token).is_err() {
        return Err(service_error("invalid ID token from the token endpoint"));
    }
    Ok(IdToken {
        value: token.id_token,
        expires_at,
    })
}

fn is_timeout(error: &std::io::Error) -> bool {
    error
        .get_ref()
        .and_then(|source| source.downcast_ref::<reqwest::Error>())
        .is_some_and(reqwest::Error::is_timeout)
}

fn read_stream(
    reader: impl BufRead,
    text_count: usize,
    mut on_chunk: impl FnMut(usize, &str) -> Result<()>,
) -> Result<()> {
    let mut pending = String::new();
    let mut seen = vec![false; text_count];
    for line in reader.lines() {
        let line = line.map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData {
                service_error("PLaMo Translate returned a non-UTF-8 stream")
            } else if is_timeout(&error) {
                anyhow::anyhow!("PLaMo Translate: request timed out")
            } else {
                anyhow::anyhow!(
                    "failed to read the PLaMo Translate stream ({})",
                    error.kind()
                )
            }
        })?;
        let Some(data) = line.strip_prefix("data:") else {
            if line.is_empty() && !pending.is_empty() {
                return Err(service_error("incomplete event from PLaMo Translate"));
            }
            continue;
        };
        let data = data.strip_prefix(' ').unwrap_or(data);
        if data == "[DONE]" {
            if !pending.is_empty() {
                return Err(service_error("incomplete event from PLaMo Translate"));
            }
            if let Some(index) = seen.iter().position(|seen| !seen) {
                return Err(service_error(format!(
                    "PLaMo Translate did not answer for text {index}"
                )));
            }
            return Ok(());
        }

        // The service can send consecutive single-line events without a blank
        // separator. Keep supporting those, and join split JSON data fields.
        if !pending.is_empty() {
            pending.push('\n');
        }
        pending.push_str(data);
        let event: Event = match serde_json::from_str(&pending) {
            Ok(event) => event,
            Err(error) if error.is_eof() => continue,
            Err(_) => return Err(service_error("invalid event from PLaMo Translate")),
        };
        pending.clear();
        for chunk in event.results {
            let Some(seen) = seen.get_mut(chunk.index) else {
                return Err(service_error(
                    "PLaMo Translate answered for an unexpected text index",
                ));
            };
            *seen = true;
            on_chunk(chunk.index, &chunk.text)?;
        }
    }
    Err(service_error("PLaMo Translate stream ended before [DONE]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_text_request_omits_burst_and_auto_source() {
        let request = TranslateRequest {
            burst: false,
            format: "plain",
            source_language: None,
            source_text: &["こんにちは"],
            stream: true,
            target_language: "en",
            writing_style: None,
        };
        assert_eq!(
            serde_json::to_string(&request).unwrap(),
            r#"{"format":"plain","sourceText":["こんにちは"],"stream":true,"targetLanguage":"en"}"#
        );
    }

    #[test]
    fn batch_request_sends_burst() {
        let request = TranslateRequest {
            burst: true,
            format: "html",
            source_language: Some("en"),
            source_text: &["Fonts", "Faces"],
            stream: true,
            target_language: "ja",
            writing_style: None,
        };
        assert_eq!(
            serde_json::to_string(&request).unwrap(),
            r#"{"burst":true,"format":"html","sourceLanguage":"en","sourceText":["Fonts","Faces"],"stream":true,"targetLanguage":"ja"}"#
        );
    }

    #[test]
    fn stream_without_done_is_an_error() {
        let body = concat!(
            r#"data: {"results":[{"index":0,"text":"Hello","completed":false}]}"#,
            "\n"
        );
        let mut collected = String::new();
        let result = read_stream(body.as_bytes(), 1, |_, text| {
            collected.push_str(text);
            Ok(())
        });
        let error = result.unwrap_err();
        assert_eq!(
            error.to_string(),
            "PLaMo Translate stream ended before [DONE]"
        );
        assert!(error.is::<ServiceError>());
        assert_eq!(collected, "Hello");

        let empty = read_stream("".as_bytes(), 1, |_, _| Ok(()));
        assert!(empty.is_err());
    }

    #[test]
    fn data_without_space_is_parsed() {
        let body = concat!(
            r#"data:{"results":[{"index":0,"text":"Hello","completed":true}]}"#,
            "\n",
            "data:[DONE]\n"
        );
        let mut collected = String::new();
        read_stream(body.as_bytes(), 1, |_, text| {
            collected.push_str(text);
            Ok(())
        })
        .unwrap();
        assert_eq!(collected, "Hello");
    }

    const TOKEN: &str = r#"{"id_token":"test-id-token","expires_in":"3600"}"#;

    const TRANSLATION: &str = concat!(
        ": keepalive\r\n",
        "data: {\"results\": [\r\n",
        "data: {\"index\":1,\"text\":\"  後半\\n\"}]}\r\n",
        "\r\n",
        "data:{\"results\":[{\"index\":0,\"text\":\" first\\n\"}]}\r\n",
        "data: {\"results\":[{\"index\":1,\"text\":\"です。 \"}]}\r\n",
        "data: [DONE]\r\n",
    );

    struct Mock {
        address: std::net::SocketAddr,
        handle: std::thread::JoinHandle<Vec<(String, String)>>,
    }

    struct Reply {
        status: &'static str,
        headers: &'static str,
        body: &'static str,
        delivery: Delivery,
    }

    #[derive(Clone, Copy)]
    enum Delivery {
        Complete,
        /// Close the connection before the announced length is sent.
        Truncated,
        /// Send nothing after the headers until the client gives up.
        Stalled,
        /// Send comment lines well past the request timeout, then the body.
        KeepAlive,
    }

    fn reply(status: &'static str, body: &'static str) -> Reply {
        Reply {
            status,
            headers: "",
            body,
            delivery: Delivery::Complete,
        }
    }

    impl Reply {
        fn send(&self, connection: &mut std::net::TcpStream) {
            use std::io::Write;

            const KEEPALIVE: &str = ": keepalive\n";
            const KEEPALIVES: usize = 60;
            const INTERVAL: Duration = Duration::from_millis(50);

            let length = match self.delivery {
                Delivery::Complete => self.body.len(),
                Delivery::Truncated | Delivery::Stalled => self.body.len() + 1,
                Delivery::KeepAlive => KEEPALIVE.len() * KEEPALIVES + self.body.len(),
            };
            write!(
                connection,
                "HTTP/1.1 {}\r\nContent-Length: {length}\r\nConnection: close\r\n{}\r\n",
                self.status, self.headers,
            )
            .unwrap();
            match self.delivery {
                Delivery::Complete | Delivery::Truncated => {}
                Delivery::Stalled => {
                    std::thread::sleep(INTERVAL * KEEPALIVES as u32);
                    return;
                }
                Delivery::KeepAlive => {
                    for _ in 0..KEEPALIVES {
                        if connection.write_all(KEEPALIVE.as_bytes()).is_err() {
                            return;
                        }
                        std::thread::sleep(INTERVAL);
                    }
                }
            }
            // The client may already have timed out and closed the connection.
            let _ = connection.write_all(self.body.as_bytes());
        }
    }

    impl Mock {
        fn start(replies: Vec<Option<Reply>>) -> Self {
            use std::io::Read;
            use std::net::{Ipv4Addr, TcpListener};

            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = listener.local_addr().unwrap();
            let handle = std::thread::spawn(move || {
                let mut requests = Vec::new();
                for reply in replies {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    let mut connection = loop {
                        match listener.accept() {
                            Ok((connection, _)) => break connection,
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                assert!(Instant::now() < deadline, "mock request was not sent");
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            Err(error) => panic!("mock listener failed: {error}"),
                        }
                    };
                    connection.set_nonblocking(false).unwrap();
                    connection
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut reader = BufReader::new(&mut connection);
                    let mut headers = String::new();
                    let mut length = 0;
                    loop {
                        let mut line = String::new();
                        assert_ne!(
                            reader.read_line(&mut line).unwrap(),
                            0,
                            "incomplete mock request"
                        );
                        if line == "\r\n" {
                            break;
                        }
                        if let Some((name, value)) = line.split_once(':')
                            && name.eq_ignore_ascii_case("content-length")
                        {
                            length = value.trim().parse().unwrap();
                        }
                        headers.push_str(&line);
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    requests.push((headers, String::from_utf8(body).unwrap()));
                    if let Some(reply) = reply {
                        reply.send(&mut connection);
                    }
                }
                requests
            });
            Self { address, handle }
        }

        fn sign_in(&self) -> Result<Translator> {
            self.sign_in_with_timeout(Duration::from_secs(3))
        }

        fn sign_in_with_timeout(&self, timeout: Duration) -> Result<Translator> {
            Translator::sign_in_with(
                client_builder().no_proxy().tls_certs_only([]).build()?,
                &Auth {
                    api_key: "test-api-key".into(),
                    refresh_token: "test-refresh-token".into(),
                },
                Endpoints {
                    token: format!("http://{}/token", self.address),
                    translate: format!("http://{}/translate-stream", self.address),
                },
                timeout,
            )
        }

        fn requests(self) -> Vec<(String, String)> {
            self.handle.join().unwrap()
        }
    }

    fn options(direction: &Direction) -> Options<'_> {
        Options {
            direction,
            format: Format::Html,
            writing_style: Some("polite"),
        }
    }

    #[test]
    fn retries_throttling_and_unavailability_and_assembles_batch_in_order() {
        let too_many = Reply {
            status: "429 Too Many Requests",
            headers: "Retry-After: 0\r\n",
            body: "",
            delivery: Delivery::Complete,
        };
        let unavailable = Reply {
            status: "503 Service Unavailable",
            headers: "Retry-After: 0\r\n",
            body: "",
            delivery: Delivery::Complete,
        };
        let mock = Mock::start(vec![
            Some(reply("200 OK", TOKEN)),
            Some(too_many),
            Some(unavailable),
            Some(reply("200 OK", TRANSLATION)),
        ]);
        let translator = mock.sign_in().unwrap();
        let direction = Direction {
            source: Some("en"),
            target: "ja",
        };
        let options = options(&direction);
        assert!(
            translator
                .translate_batch(&[], &options)
                .unwrap()
                .is_empty()
        );
        assert!(translator.translate_batch(&[" \n"], &options).is_err());
        let texts = ["  <p>first</p>\n", "Second"];
        assert_eq!(
            translator.translate_batch(&texts, &options).unwrap(),
            [" first\n", "  後半\nです。 "],
        );

        let requests = mock.requests();
        assert!(requests[0].0.starts_with("POST /token?key=test-api-key "));
        assert!(requests[0].1.contains("refresh_token=test-refresh-token"));
        for (headers, body) in &requests[1..] {
            assert!(headers.starts_with("POST /translate-stream "));
            assert!(headers.contains("authorization: Bearer test-id-token"));
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(body).unwrap(),
                serde_json::json!({
                    "burst": true, "format": "html", "sourceLanguage": "en",
                    "sourceText": texts, "stream": true, "targetLanguage": "ja",
                    "writingStyle": "polite",
                }),
            );
        }
    }

    #[test]
    fn excessive_retry_after_returns_a_rate_limit_service_error() {
        let mock = Mock::start(vec![
            Some(reply("200 OK", TOKEN)),
            Some(Reply {
                status: "429 Too Many Requests",
                headers: "Retry-After: 31\r\n",
                body: "private response",
                delivery: Delivery::Complete,
            }),
        ]);
        let translator = mock.sign_in().unwrap();
        let direction = Direction {
            source: Some("en"),
            target: "ja",
        };
        let error = translator
            .translate_batch(&["sample"], &options(&direction))
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "PLaMo Translate returned HTTP 429 (rate limited; try again later)"
        );
        assert!(error.is::<ServiceError>());
        assert!(!format!("{error:?}").contains("private response"));
        mock.requests();
    }

    #[test]
    fn retry_delay_rejects_an_invalid_header_and_non_transient_status() {
        let fallback = Duration::from_secs(5);
        assert_eq!(
            retry_delay(StatusCode::TOO_MANY_REQUESTS, None, fallback),
            Some(fallback)
        );
        assert_eq!(
            retry_delay(StatusCode::NOT_IMPLEMENTED, None, fallback),
            None
        );
        assert_eq!(
            retry_delay(
                StatusCode::TOO_MANY_REQUESTS,
                Some(&HeaderValue::from_static("unknown")),
                fallback
            ),
            None,
        );
    }

    #[test]
    fn invalid_token_response_or_lifetime_is_a_redacted_service_error() {
        for body in [
            "private invalid response",
            r#"{"id_token":"private invalid token","expires_in":"18446744073709551615"}"#,
        ] {
            let mock = Mock::start(vec![Some(reply("200 OK", body))]);
            let error = mock.sign_in().err().unwrap();
            assert!(error.is::<ServiceError>());
            assert!(!format!("{error:?}").contains("private"));
            mock.requests();
        }
    }

    #[test]
    fn token_transport_failure_does_not_include_the_query_or_body() {
        let mock = Mock::start(vec![None]);
        let error = mock.sign_in().err().unwrap();
        assert_eq!(error.to_string(), "token endpoint: request failed");
        assert!(!format!("{error:?}").contains("test-api-key"));
        assert!(!format!("{error:?}").contains("test-refresh-token"));
        mock.requests();
    }

    #[test]
    fn token_redirect_is_not_followed() {
        let mock = Mock::start(vec![Some(Reply {
            status: "307 Temporary Redirect",
            headers: "Location: /unexpected\r\n",
            body: "",
            delivery: Delivery::Complete,
        })]);
        let error = mock.sign_in().err().unwrap();
        assert_eq!(error.to_string(), "token refresh failed (HTTP 307)");
        mock.requests();
    }

    #[test]
    fn missing_invalid_or_out_of_range_events_fail_without_echoing_payload() {
        for sample in [
            "data:[DONE]\n",
            "data: private response\n",
            "data: {\"results\":[{\"index\":1,\"text\":\"private response\"}]}\n",
            "data: {\"results\":\n\n",
        ] {
            let error = read_stream(sample.as_bytes(), 1, |_, _| Ok(())).unwrap_err();
            assert!(error.is::<ServiceError>());
            assert!(!format!("{error:?}").contains("private response"));
        }
    }

    const SHORT_TIMEOUT: Duration = Duration::from_millis(500);

    fn translate_with(delivery: Delivery) -> anyhow::Error {
        const BODY: &str = "data: {\"results\":[{\"index\":0,\"text\":\"訳\"}]}\ndata: [DONE]\n";
        let body = match delivery {
            Delivery::Truncated => ": keepalive\n",
            _ => BODY,
        };
        let mock = Mock::start(vec![
            Some(reply("200 OK", TOKEN)),
            Some(Reply {
                delivery,
                ..reply("200 OK", body)
            }),
        ]);
        let translator = mock.sign_in_with_timeout(SHORT_TIMEOUT).unwrap();
        let direction = Direction {
            source: Some("en"),
            target: "ja",
        };
        let error = translator
            .translate_batch(&["sample"], &options(&direction))
            .unwrap_err();
        mock.requests();
        error
    }

    #[test]
    fn total_timeout_ends_a_stream_that_keeps_sending() {
        let error = translate_with(Delivery::KeepAlive);
        assert_eq!(error.to_string(), "PLaMo Translate: request timed out");
        assert!(!error.is::<ServiceError>());
    }

    #[test]
    fn stalled_stream_is_reported_as_a_timeout() {
        let error = translate_with(Delivery::Stalled);
        assert_eq!(error.to_string(), "PLaMo Translate: request timed out");
        assert!(!error.is::<ServiceError>());
    }

    #[test]
    fn truncated_stream_is_a_transport_error() {
        let error = translate_with(Delivery::Truncated);
        assert!(error.to_string().starts_with("failed to read"), "{error}");
        assert!(!error.is::<ServiceError>());
    }

    #[test]
    fn interrupted_token_response_is_a_transport_error() {
        for (delivery, message) in [
            (Delivery::Truncated, "token endpoint: request failed"),
            (Delivery::Stalled, "token endpoint: request timed out"),
        ] {
            let mock = Mock::start(vec![Some(Reply {
                delivery,
                ..reply("200 OK", TOKEN)
            })]);
            let error = mock.sign_in_with_timeout(SHORT_TIMEOUT).err().unwrap();
            assert_eq!(error.to_string(), message);
            assert!(!error.is::<ServiceError>());
            mock.requests();
        }
    }
}
