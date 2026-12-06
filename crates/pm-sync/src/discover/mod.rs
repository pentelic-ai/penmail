//! IMAP/SMTP autodiscovery and live connection testing (Doop `onboarding-04-manual-imap`).
//!
//! - [`discover`]: given an email address, looks up MX records (to identify the provider),
//!   tries Mozilla ISPDB-style autoconfig XML (`autoconfig.<domain>`, `/.well-known/autoconfig`,
//!   `autoconfig.thunderbird.net`), queries RFC 6186 SRV records (`_imaps._tcp`, `_imap._tcp`,
//!   `_submissions._tcp`, `_submission._tcp`), falls back to MX-known hosts or common host
//!   guesses (`imap.<domain>`, `smtp.<domain>`), and probes IMAP TLS + `CAPABILITY` (for `IDLE`).
//! - [`test`]: given [`ImapSettings`] and a password, verifies DNS resolution, IMAP TLS,
//!   IMAP authentication + `CAPABILITY`, and SMTP submission authentication, streaming each step.
//!
//! All network I/O sits behind [`Resolver`], [`Fetcher`], [`ImapProbe`], and [`ConnectionTester`]
//! so unit tests run purely on fixtures with no network access.

pub mod autoconfig;
pub mod dns;

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::Stream;
use pm_core::{AccountId, Endpoint, ImapSettings, Security};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::imap::{ImapProvider, Stream as ImapStream};
use crate::{Error, Result};

const FETCH_TIMEOUT: Duration = Duration::from_secs(4);
const PROBE_TIMEOUT: Duration = Duration::from_secs(6);

/// Outcome state of one autodiscovery or connection-test log row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepStatus {
    Pending,
    Ok,
    Fail,
    Skip,
}

/// One row in the autodiscovery or connection-test log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub label: String,
    pub value: String,
    pub status: StepStatus,
    pub detail: String,
    pub elapsed_ms: u64,
}

impl Step {
    pub fn new(label: impl Into<String>, value: impl Into<String>, status: StepStatus, detail: impl Into<String>, elapsed_ms: u64) -> Self {
        Self { label: label.into(), value: value.into(), status, detail: detail.into(), elapsed_ms }
    }
}

/// Where autodiscovery resolved the server endpoints from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoverySource {
    Autoconfig,
    Ispdb,
    Srv,
    MxKnown,
    Guess,
}

/// Final result yielded at the end of [`discover`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoverOutcome {
    pub settings: Option<ImapSettings>,
    pub provider_name: Option<String>,
    pub mx_hint: Option<String>,
    pub source: Option<DiscoverySource>,
    pub tls_verified: bool,
    pub idle_supported: bool,
    pub elapsed_ms: u64,
}

/// Events streamed by [`discover`] / [`discover_with`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiscoverEvent {
    Step { index: usize, step: Step },
    MxHint { provider: Option<String>, hint: String },
    Done(DiscoverOutcome),
}

/// Final result yielded at the end of [`test`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestOutcome {
    pub ok: bool,
    pub idle_supported: bool,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

/// Events streamed by [`test`] / [`test_with`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestEvent {
    Step { index: usize, step: Step },
    Done(TestOutcome),
}

/// A `futures::Stream` backed by an unbounded channel.
#[derive(Debug)]
pub struct EventStream<T> {
    rx: mpsc::UnboundedReceiver<T>,
}

impl<T> EventStream<T> {
    /// Receives the next event without requiring callers to import `futures::StreamExt`.
    pub async fn next(&mut self) -> Option<T> {
        self.rx.recv().await
    }
}

impl<T> Stream for EventStream<T> {
    type Item = T;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

/// Unauthenticated IMAP TLS + capability probe result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeInfo {
    pub tls_label: String,
    pub idle: bool,
    pub capabilities: Vec<String>,
}

#[async_trait]
pub trait Resolver: Send + Sync + 'static {
    async fn srv(&self, name: &str) -> Result<Vec<dns::Srv>>;
    async fn mx(&self, domain: &str) -> Result<Vec<dns::Mx>>;
}

#[async_trait]
pub trait Fetcher: Send + Sync + 'static {
    async fn get_text(&self, url: &str) -> Result<Option<String>>;
}

#[async_trait]
pub trait ImapProbe: Send + Sync + 'static {
    async fn probe_capabilities(&self, ep: &Endpoint) -> Result<ProbeInfo>;
}

#[async_trait]
pub trait ConnectionTester: Send + Sync + 'static {
    async fn resolve(&self, host: &str, port: u16) -> Result<String>;
    async fn imap_tls(&self, ep: &Endpoint) -> Result<String>;
    async fn imap_auth_and_caps(&self, settings: &ImapSettings, password: &str) -> Result<ProbeInfo>;
    async fn smtp_test(&self, settings: &ImapSettings, password: &str) -> Result<String>;
}

/// System DNS resolver backed by [`dns::System`].
#[derive(Debug, Default)]
pub struct SystemResolver(dns::System);

#[async_trait]
impl Resolver for SystemResolver {
    async fn srv(&self, name: &str) -> Result<Vec<dns::Srv>> {
        let r = self.0.lookup(name, dns::TYPE_SRV).await?;
        Ok(dns::srv_records(&r))
    }

    async fn mx(&self, domain: &str) -> Result<Vec<dns::Mx>> {
        let r = self.0.lookup(domain, dns::TYPE_MX).await?;
        Ok(dns::mx_records(&r))
    }
}

/// System HTTP fetcher for autoconfig XML.
#[derive(Debug, Clone)]
pub struct HttpFetcher {
    http: reqwest::Client,
}

impl Default for HttpFetcher {
    fn default() -> Self {
        let http = reqwest::Client::builder().timeout(FETCH_TIMEOUT).build().unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }
}

#[async_trait]
impl Fetcher for HttpFetcher {
    async fn get_text(&self, url: &str) -> Result<Option<String>> {
        let res = self.http.get(url).send().await.map_err(|e| Error::Other(e.to_string()))?;
        if !res.status().is_success() {
            return Ok(None);
        }
        let body = res.text().await.map_err(|e| Error::Other(e.to_string()))?;
        Ok(Some(body))
    }
}

/// Live unauthenticated IMAP TLS + CAPABILITY probe.
#[derive(Debug, Default)]
pub struct SystemProbe;

#[async_trait]
impl ImapProbe for SystemProbe {
    async fn probe_capabilities(&self, ep: &Endpoint) -> Result<ProbeInfo> {
        let host = ep.host.clone();
        let tcp = tokio::time::timeout(PROBE_TIMEOUT, TcpStream::connect((ep.host.as_str(), ep.port)))
            .await
            .map_err(|_| Error::Timeout(host.clone()))?
            .map_err(|source| Error::Connect { host: host.clone(), source })?;

        let (stream, greeting_caps) = match ep.security {
            Security::Plain => {
                let mut reader = BufReader::new(tcp);
                let mut line = String::new();
                tokio::time::timeout(PROBE_TIMEOUT, reader.read_line(&mut line))
                    .await
                    .map_err(|_| Error::Timeout(host.clone()))?
                    .map_err(|source| Error::Connect { host: host.clone(), source })?;
                let caps = parse_capability_tokens(&line);
                (ImapStream::Plain(reader.into_inner()), caps)
            }
            Security::Tls => {
                let tls = tokio::time::timeout(PROBE_TIMEOUT, crate::imap::tls_wrap(&host, ep.port, tcp, None, false))
                    .await
                    .map_err(|_| Error::Timeout(host.clone()))??;
                let mut reader = BufReader::new(ImapStream::Tls(Box::new(tls)));
                let mut line = String::new();
                tokio::time::timeout(PROBE_TIMEOUT, reader.read_line(&mut line))
                    .await
                    .map_err(|_| Error::Timeout(host.clone()))?
                    .map_err(|source| Error::Connect { host: host.clone(), source })?;
                let caps = parse_capability_tokens(&line);
                (reader.into_inner(), caps)
            }
            Security::StartTls => {
                let mut reader = BufReader::new(tcp);
                let mut line = String::new();
                tokio::time::timeout(PROBE_TIMEOUT, reader.read_line(&mut line))
                    .await
                    .map_err(|_| Error::Timeout(host.clone()))?
                    .map_err(|source| Error::Connect { host: host.clone(), source })?;
                reader.get_mut().write_all(b"A000 STARTTLS\r\n").await.map_err(|source| Error::Connect { host: host.clone(), source })?;
                let mut ok = false;
                for _ in 0..8 {
                    line.clear();
                    let n = tokio::time::timeout(PROBE_TIMEOUT, reader.read_line(&mut line))
                        .await
                        .map_err(|_| Error::Timeout(host.clone()))?
                        .map_err(|source| Error::Connect { host: host.clone(), source })?;
                    if n == 0 {
                        break;
                    }
                    if line.starts_with("A000 OK") {
                        ok = true;
                        break;
                    }
                    if line.starts_with("A000 ") {
                        break;
                    }
                }
                if !ok {
                    return Err(Error::Tls { host, detail: "STARTTLS rejected".into() });
                }
                let tls = tokio::time::timeout(PROBE_TIMEOUT, crate::imap::tls_wrap(&host, ep.port, reader.into_inner(), None, true))
                    .await
                    .map_err(|_| Error::Timeout(host.clone()))??;
                (ImapStream::Tls(Box::new(tls)), Vec::new())
            }
        };

        let mut reader = BufReader::new(stream);
        reader.get_mut().write_all(b"A001 CAPABILITY\r\n").await.map_err(|source| Error::Connect { host: host.clone(), source })?;

        let mut caps = greeting_caps;
        let mut line = String::new();
        for _ in 0..32 {
            line.clear();
            let n = tokio::time::timeout(PROBE_TIMEOUT, reader.read_line(&mut line))
                .await
                .map_err(|_| Error::Timeout(host.clone()))?
                .map_err(|source| Error::Connect { host: host.clone(), source })?;
            if n == 0 {
                break;
            }
            if line.to_ascii_uppercase().starts_with("* CAPABILITY ") {
                caps.extend(parse_capability_tokens(&line));
            }
            if line.starts_with("A001 ") {
                break;
            }
        }
        let _ = reader.get_mut().write_all(b"A002 LOGOUT\r\n").await;

        let idle = caps.iter().any(|c| c.eq_ignore_ascii_case("IDLE"));
        let tls_label = security_label(ep.security).to_owned();
        Ok(ProbeInfo { tls_label, idle, capabilities: caps })
    }
}

/// Live credentialed IMAP + SMTP connection tester.
#[derive(Debug, Default)]
pub struct SystemTester;

#[async_trait]
impl ConnectionTester for SystemTester {
    async fn resolve(&self, host: &str, port: u16) -> Result<String> {
        let mut addrs = tokio::time::timeout(PROBE_TIMEOUT, tokio::net::lookup_host((host, port)))
            .await
            .map_err(|_| Error::Timeout(host.to_owned()))?
            .map_err(|source| Error::Connect { host: host.to_owned(), source })?;
        match addrs.next() {
            Some(sa) => Ok(sa.ip().to_string()),
            None => Err(Error::Other(format!("no DNS address for {host}"))),
        }
    }

    async fn imap_tls(&self, ep: &Endpoint) -> Result<String> {
        let host = ep.host.clone();
        let tcp = tokio::time::timeout(PROBE_TIMEOUT, TcpStream::connect((ep.host.as_str(), ep.port)))
            .await
            .map_err(|_| Error::Timeout(host.clone()))?
            .map_err(|source| Error::Connect { host: host.clone(), source })?;
        match ep.security {
            Security::Plain => Ok("plain".into()),
            Security::Tls => {
                let _tls = tokio::time::timeout(PROBE_TIMEOUT, crate::imap::tls_wrap(&host, ep.port, tcp, None, false))
                    .await
                    .map_err(|_| Error::Timeout(host))??;
                Ok("TLS".into())
            }
            Security::StartTls => {
                let mut client = async_imap::Client::new(tcp);
                tokio::time::timeout(PROBE_TIMEOUT, client.read_response())
                    .await
                    .map_err(|_| Error::Timeout(host.clone()))?
                    .map_err(|e| Error::Imap(e.to_string()))?;
                tokio::time::timeout(PROBE_TIMEOUT, client.run_command_and_check_ok("STARTTLS", None))
                    .await
                    .map_err(|_| Error::Timeout(host.clone()))?
                    .map_err(|e| Error::Tls { host: host.clone(), detail: e.to_string() })?;
                let _tls = tokio::time::timeout(PROBE_TIMEOUT, crate::imap::tls_wrap(&host, ep.port, client.into_inner(), None, true))
                    .await
                    .map_err(|_| Error::Timeout(host))??;
                Ok("STARTTLS".into())
            }
        }
    }

    async fn imap_auth_and_caps(&self, settings: &ImapSettings, password: &str) -> Result<ProbeInfo> {
        let provider = ImapProvider::new(AccountId::new("test"), settings.clone(), password.to_owned());
        let mut session = provider.session().await?;
        let caps = tokio::time::timeout(PROBE_TIMEOUT, session.capabilities())
            .await
            .map_err(|_| Error::Timeout("CAPABILITY".into()))?
            .map_err(|e| Error::Imap(e.to_string()))?;
        let idle = caps.has_str("IDLE");
        let mut list = Vec::new();
        for cap in ["IDLE", "MOVE", "CONDSTORE", "QRESYNC", "UIDPLUS"] {
            if caps.has_str(cap) {
                list.push(cap.to_owned());
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(3), session.logout()).await;
        Ok(ProbeInfo { tls_label: security_label(settings.imap.security).to_owned(), idle, capabilities: list })
    }

    async fn smtp_test(&self, settings: &ImapSettings, password: &str) -> Result<String> {
        crate::imap::smtp::test_connection(settings, password).await?;
        Ok(security_label(settings.smtp.security).to_owned())
    }
}

/// Runs IMAP/SMTP autodiscovery for `addr` against live DNS, autoconfig, and IMAP probe.
pub fn discover(addr: impl Into<String>) -> EventStream<DiscoverEvent> {
    discover_with(addr, Arc::new(SystemResolver::default()), Arc::new(HttpFetcher::default()), Arc::new(SystemProbe))
}

/// Runs autodiscovery using injected lookup/probe traits (for deterministic fixture tests).
pub fn discover_with(
    addr: impl Into<String>,
    resolver: Arc<dyn Resolver>,
    fetcher: Arc<dyn Fetcher>,
    probe: Arc<dyn ImapProbe>,
) -> EventStream<DiscoverEvent> {
    let addr = addr.into();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        run_discover(addr, resolver, fetcher, probe, tx).await;
    });
    EventStream { rx }
}

/// Tests IMAP and SMTP connectivity and authentication using live network transports.
pub fn test(settings: ImapSettings, password: String) -> EventStream<TestEvent> {
    test_with(settings, password, Arc::new(SystemTester))
}

/// Tests IMAP and SMTP connectivity using an injected [`ConnectionTester`] (for unit tests).
pub fn test_with(settings: ImapSettings, password: String, tester: Arc<dyn ConnectionTester>) -> EventStream<TestEvent> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        run_test(settings, password, tester, tx).await;
    });
    EventStream { rx }
}

struct MxMatch {
    provider: &'static str,
    defaults: Option<(Endpoint, Endpoint)>,
}

fn match_mx_provider(host: &str) -> Option<MxMatch> {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    let ends = |suffix: &str| h == suffix || h.ends_with(&format!(".{suffix}"));
    if ends("messagingengine.com") {
        Some(MxMatch {
            provider: "Fastmail",
            defaults: Some((
                Endpoint::new("imap.fastmail.com", 993, Security::Tls),
                Endpoint::new("smtp.fastmail.com", 465, Security::Tls),
            )),
        })
    } else if ends("mail.icloud.com") || ends("icloud.com") {
        Some(MxMatch {
            provider: "iCloud",
            defaults: Some((
                Endpoint::new("imap.mail.me.com", 993, Security::Tls),
                Endpoint::new("smtp.mail.me.com", 587, Security::StartTls),
            )),
        })
    } else if ends("migadu.com") {
        Some(MxMatch {
            provider: "Migadu",
            defaults: Some((Endpoint::new("imap.migadu.com", 993, Security::Tls), Endpoint::new("smtp.migadu.com", 465, Security::Tls))),
        })
    } else if ends("purelymail.com") {
        Some(MxMatch {
            provider: "Purelymail",
            defaults: Some((
                Endpoint::new("imap.purelymail.com", 993, Security::Tls),
                Endpoint::new("smtp.purelymail.com", 465, Security::Tls),
            )),
        })
    } else if ends("zoho.com") || ends("zohomail.com") || ends("zoho.eu") {
        Some(MxMatch {
            provider: "Zoho",
            defaults: Some((Endpoint::new("imap.zoho.com", 993, Security::Tls), Endpoint::new("smtp.zoho.com", 465, Security::Tls))),
        })
    } else if ends("yahoodns.net") {
        Some(MxMatch {
            provider: "Yahoo",
            defaults: Some((
                Endpoint::new("imap.mail.yahoo.com", 993, Security::Tls),
                Endpoint::new("smtp.mail.yahoo.com", 465, Security::Tls),
            )),
        })
    } else if ends("protonmail.ch") {
        Some(MxMatch { provider: "Proton", defaults: None })
    } else if ends("protection.outlook.com") {
        Some(MxMatch { provider: "Microsoft 365", defaults: None })
    } else if ends("google.com") || ends("googlemail.com") {
        Some(MxMatch { provider: "Google", defaults: None })
    } else {
        None
    }
}

fn security_label(sec: Security) -> &'static str {
    match sec {
        Security::Tls => "TLS",
        Security::StartTls => "STARTTLS",
        Security::Plain => "plain",
    }
}

fn parse_capability_tokens(line: &str) -> Vec<String> {
    let upper = line.to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix("* CAPABILITY ") {
        return rest.split_whitespace().map(str::to_owned).collect();
    }
    if let Some(start) = upper.find("[CAPABILITY ")
        && let Some(end) = upper[start + 12..].find(']')
    {
        return upper[start + 12..start + 12 + end].split_whitespace().map(str::to_owned).collect();
    }
    Vec::new()
}

fn short_error(e: &Error) -> String {
    let s = e.to_string();
    if s.len() > 64 { format!("{}...", &s[..61]) } else { s }
}

async fn run_discover(
    addr: String,
    resolver: Arc<dyn Resolver>,
    fetcher: Arc<dyn Fetcher>,
    probe: Arc<dyn ImapProbe>,
    tx: mpsc::UnboundedSender<DiscoverEvent>,
) {
    let t0 = Instant::now();
    let email = addr.trim();
    let Some((_, domain_raw)) = email.rsplit_once('@') else {
        let _ = tx.send(DiscoverEvent::Step {
            index: 0,
            step: Step::new("AUTODISCOVERY", "invalid email address", StepStatus::Fail, "invalid", 0),
        });
        let _ = tx.send(DiscoverEvent::Done(DiscoverOutcome {
            settings: None,
            provider_name: None,
            mx_hint: None,
            source: None,
            tls_verified: false,
            idle_supported: false,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        }));
        return;
    };
    let domain = domain_raw.trim().to_ascii_lowercase();
    if domain.is_empty() || !domain.contains('.') {
        let _ = tx.send(DiscoverEvent::Done(DiscoverOutcome {
            settings: None,
            provider_name: None,
            mx_hint: None,
            source: None,
            tls_verified: false,
            idle_supported: false,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        }));
        return;
    }

    // 1. MX lookup (identifies known providers for the hint line and fallback defaults).
    let mut provider_name: Option<String> = None;
    let mut mx_hint: Option<String> = None;
    let mut mx_defaults: Option<(Endpoint, Endpoint)> = None;
    if let Ok(mxs) = resolver.mx(&domain).await
        && let Some(first) = mxs.first()
    {
        if let Some(m) = match_mx_provider(&first.host) {
            provider_name = Some(m.provider.to_owned());
            mx_defaults = m.defaults;
            let hint = format!("MX records matched {} ({})", m.provider, first.host);
            let _ = tx.send(DiscoverEvent::MxHint { provider: provider_name.clone(), hint: hint.clone() });
            mx_hint = Some(hint);
        } else {
            let hint = format!("MX records found ({})", first.host);
            let _ = tx.send(DiscoverEvent::MxHint { provider: None, hint: hint.clone() });
            mx_hint = Some(hint);
        }
    }

    let mut imap_ep: Option<Endpoint> = None;
    let mut smtp_ep: Option<Endpoint> = None;
    let mut username: String = email.to_owned();
    let mut source: Option<DiscoverySource> = None;
    let mut imap_label = String::new();
    let mut smtp_label = String::new();

    // 2. Mozilla ISPDB / domain autoconfig XML.
    let encoded: String = url::form_urlencoded::byte_serialize(email.as_bytes()).collect();
    let urls = [
        (format!("https://autoconfig.{domain}/mail/config-v1.1.xml?emailaddress={encoded}"), DiscoverySource::Autoconfig, "AUTOCONFIG"),
        (
            format!("https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress={encoded}"),
            DiscoverySource::Autoconfig,
            "AUTOCONFIG",
        ),
        (format!("https://autoconfig.thunderbird.net/v1.1/{domain}"), DiscoverySource::Ispdb, "ISPDB"),
    ];
    for (url, src, tag) in urls {
        let step_t0 = Instant::now();
        if let Ok(Some(xml)) = fetcher.get_text(&url).await
            && let Some(cfg) = autoconfig::parse(&xml, email)
        {
            if let Some(name) = cfg.display_name
                && provider_name.is_none()
            {
                provider_name = Some(name);
            }
            if let Some(u) = cfg.username {
                username = u;
            }
            if let Some(ep) = cfg.imap {
                imap_ep = Some(ep);
                imap_label = format!("{tag} IMAP");
            }
            if let Some(ep) = cfg.smtp {
                smtp_ep = Some(ep);
                smtp_label = format!("{tag} SMTP");
            }
            if imap_ep.is_some() || smtp_ep.is_some() {
                source = Some(src);
                let ms = step_t0.elapsed().as_millis() as u64;
                if let Some(ep) = &imap_ep {
                    let _ = tx.send(DiscoverEvent::Step {
                        index: 0,
                        step: Step::new(&imap_label, format!("{}:{}", ep.host, ep.port), StepStatus::Ok, security_label(ep.security), ms),
                    });
                }
                if let Some(ep) = &smtp_ep {
                    let _ = tx.send(DiscoverEvent::Step {
                        index: 1,
                        step: Step::new(&smtp_label, format!("{}:{}", ep.host, ep.port), StepStatus::Ok, security_label(ep.security), ms),
                    });
                }
                break;
            }
        }
    }

    // 3. RFC 6186 SRV records (_imaps._tcp / _imap._tcp, _submissions._tcp / _submission._tcp).
    if imap_ep.is_none() {
        let step_t0 = Instant::now();
        let _ = tx.send(DiscoverEvent::Step {
            index: 0,
            step: Step::new("SRV _imaps._tcp", format!("_imaps._tcp.{domain}"), StepStatus::Pending, "checking", 0),
        });
        if let Ok(srvs) = resolver.srv(&format!("_imaps._tcp.{domain}")).await
            && let Some(s) = srvs.first()
        {
            let ep = Endpoint::new(s.target.clone(), s.port, Security::Tls);
            imap_label = "SRV _imaps._tcp".into();
            source.get_or_insert(DiscoverySource::Srv);
            let ms = step_t0.elapsed().as_millis() as u64;
            let _ = tx.send(DiscoverEvent::Step {
                index: 0,
                step: Step::new(&imap_label, format!("{}:{}", ep.host, ep.port), StepStatus::Ok, "TLS", ms),
            });
            imap_ep = Some(ep);
        } else if let Ok(srvs) = resolver.srv(&format!("_imap._tcp.{domain}")).await
            && let Some(s) = srvs.first()
        {
            let ep = Endpoint::new(s.target.clone(), s.port, Security::StartTls);
            imap_label = "SRV _imap._tcp".into();
            source.get_or_insert(DiscoverySource::Srv);
            let ms = step_t0.elapsed().as_millis() as u64;
            let _ = tx.send(DiscoverEvent::Step {
                index: 0,
                step: Step::new(&imap_label, format!("{}:{}", ep.host, ep.port), StepStatus::Ok, "STARTTLS", ms),
            });
            imap_ep = Some(ep);
        }
    }

    if smtp_ep.is_none() {
        let step_t0 = Instant::now();
        let _ = tx.send(DiscoverEvent::Step {
            index: 1,
            step: Step::new("SRV _submissions._tcp", format!("_submissions._tcp.{domain}"), StepStatus::Pending, "checking", 0),
        });
        if let Ok(srvs) = resolver.srv(&format!("_submissions._tcp.{domain}")).await
            && let Some(s) = srvs.first()
        {
            let ep = Endpoint::new(s.target.clone(), s.port, Security::Tls);
            smtp_label = "SRV _submissions._tcp".into();
            source.get_or_insert(DiscoverySource::Srv);
            let ms = step_t0.elapsed().as_millis() as u64;
            let _ = tx.send(DiscoverEvent::Step {
                index: 1,
                step: Step::new(&smtp_label, format!("{}:{}", ep.host, ep.port), StepStatus::Ok, "TLS", ms),
            });
            smtp_ep = Some(ep);
        } else if let Ok(srvs) = resolver.srv(&format!("_submission._tcp.{domain}")).await
            && let Some(s) = srvs.first()
        {
            let ep = Endpoint::new(s.target.clone(), s.port, Security::StartTls);
            smtp_label = "SRV _submission._tcp".into();
            source.get_or_insert(DiscoverySource::Srv);
            let ms = step_t0.elapsed().as_millis() as u64;
            let _ = tx.send(DiscoverEvent::Step {
                index: 1,
                step: Step::new(&smtp_label, format!("{}:{}", ep.host, ep.port), StepStatus::Ok, "STARTTLS", ms),
            });
            smtp_ep = Some(ep);
        }
    }

    // 4. Fallback: MX-known provider defaults, else ImapSettings::guess().
    let guess = ImapSettings::guess(email);
    if imap_ep.is_none() {
        let (ep, lbl, src, detail) = if let Some((im, _)) = &mx_defaults {
            (im.clone(), "MX IMAP".to_owned(), DiscoverySource::MxKnown, security_label(im.security).to_owned())
        } else if let Some(g) = &guess {
            (g.imap.clone(), "HOST GUESS IMAP".to_owned(), DiscoverySource::Guess, format!("{} · guessed", security_label(g.imap.security)))
        } else {
            (
                Endpoint::new(format!("imap.{domain}"), 993, Security::Tls),
                "HOST GUESS IMAP".to_owned(),
                DiscoverySource::Guess,
                "TLS · guessed".to_owned(),
            )
        };
        imap_label = lbl;
        source.get_or_insert(src);
        let status = if src == DiscoverySource::Guess { StepStatus::Skip } else { StepStatus::Ok };
        let _ =
            tx.send(DiscoverEvent::Step { index: 0, step: Step::new(&imap_label, format!("{}:{}", ep.host, ep.port), status, detail, 0) });
        imap_ep = Some(ep);
    }

    if smtp_ep.is_none() {
        let (ep, lbl, src, detail) = if let Some((_, sm)) = &mx_defaults {
            (sm.clone(), "MX SMTP".to_owned(), DiscoverySource::MxKnown, security_label(sm.security).to_owned())
        } else if let Some(g) = &guess {
            (g.smtp.clone(), "HOST GUESS SMTP".to_owned(), DiscoverySource::Guess, format!("{} · guessed", security_label(g.smtp.security)))
        } else {
            (
                Endpoint::new(format!("smtp.{domain}"), 465, Security::Tls),
                "HOST GUESS SMTP".to_owned(),
                DiscoverySource::Guess,
                "TLS · guessed".to_owned(),
            )
        };
        smtp_label = lbl;
        source.get_or_insert(src);
        let status = if src == DiscoverySource::Guess { StepStatus::Skip } else { StepStatus::Ok };
        let _ =
            tx.send(DiscoverEvent::Step { index: 1, step: Step::new(&smtp_label, format!("{}:{}", ep.host, ep.port), status, detail, 0) });
        smtp_ep = Some(ep);
    }

    // 5. Probe IMAP TLS + CAPABILITY (IDLE).
    let mut tls_verified = false;
    let mut idle_supported = false;
    if let Some(ep) = &imap_ep {
        let step_t0 = Instant::now();
        let _ = tx.send(DiscoverEvent::Step {
            index: 2,
            step: Step::new("IMAP CAPABILITY", "probing TLS & IDLE", StepStatus::Pending, "checking", 0),
        });
        match probe.probe_capabilities(ep).await {
            Ok(info) => {
                let ms = step_t0.elapsed().as_millis() as u64;
                tls_verified = true;
                idle_supported = info.idle;
                // Upgrade IMAP step status/detail with verified TLS label.
                let _ = tx.send(DiscoverEvent::Step {
                    index: 0,
                    step: Step::new(&imap_label, format!("{}:{}", ep.host, ep.port), StepStatus::Ok, info.tls_label, ms),
                });
                let (val, det) = if info.idle { ("IDLE supported", "push ready") } else { ("IMAP4rev1", "polling") };
                let _ = tx.send(DiscoverEvent::Step { index: 2, step: Step::new("IMAP CAPABILITY", val, StepStatus::Ok, det, ms) });
            }
            Err(e) => {
                let ms = step_t0.elapsed().as_millis() as u64;
                let det = match &e {
                    Error::Tls { .. } => "TLS failed",
                    Error::Timeout(_) => "timed out",
                    _ => "unreachable",
                };
                let _ = tx
                    .send(DiscoverEvent::Step { index: 2, step: Step::new("IMAP CAPABILITY", short_error(&e), StepStatus::Fail, det, ms) });
            }
        }
    }

    let settings = match (imap_ep, smtp_ep) {
        (Some(imap), Some(smtp)) => Some(ImapSettings { imap, smtp, username }),
        _ => None,
    };

    let _ = tx.send(DiscoverEvent::Done(DiscoverOutcome {
        settings,
        provider_name,
        mx_hint,
        source,
        tls_verified,
        idle_supported,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    }));
}

async fn run_test(settings: ImapSettings, password: String, tester: Arc<dyn ConnectionTester>, tx: mpsc::UnboundedSender<TestEvent>) {
    let t0 = Instant::now();
    let imap_addr = format!("{}:{}", settings.imap.host, settings.imap.port);
    let smtp_addr = format!("{}:{}", settings.smtp.host, settings.smtp.port);

    // Step 0: DNS resolve
    let s0 = Instant::now();
    let _ = tx.send(TestEvent::Step { index: 0, step: Step::new("DNS RESOLVE", &settings.imap.host, StepStatus::Pending, "resolving", 0) });
    match tester.resolve(&settings.imap.host, settings.imap.port).await {
        Ok(ip) => {
            let ms = s0.elapsed().as_millis() as u64;
            let _ = tx.send(TestEvent::Step {
                index: 0,
                step: Step::new("DNS RESOLVE", format!("{} ({ip})", settings.imap.host), StepStatus::Ok, "resolved", ms),
            });
        }
        Err(e) => {
            let ms = s0.elapsed().as_millis() as u64;
            let msg = e.to_string();
            let _ =
                tx.send(TestEvent::Step { index: 0, step: Step::new("DNS RESOLVE", short_error(&e), StepStatus::Fail, "DNS failed", ms) });
            let _ = tx.send(TestEvent::Done(TestOutcome {
                ok: false,
                idle_supported: false,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                error: Some(msg),
            }));
            return;
        }
    }

    // Step 1: IMAP TLS
    let s1 = Instant::now();
    let _ = tx.send(TestEvent::Step { index: 1, step: Step::new("IMAP TLS", &imap_addr, StepStatus::Pending, "handshake", 0) });
    match tester.imap_tls(&settings.imap).await {
        Ok(tls_label) => {
            let ms = s1.elapsed().as_millis() as u64;
            let _ = tx.send(TestEvent::Step { index: 1, step: Step::new("IMAP TLS", &imap_addr, StepStatus::Ok, tls_label, ms) });
        }
        Err(e) => {
            let ms = s1.elapsed().as_millis() as u64;
            let msg = e.to_string();
            let _ = tx.send(TestEvent::Step { index: 1, step: Step::new("IMAP TLS", short_error(&e), StepStatus::Fail, "TLS failed", ms) });
            let _ = tx.send(TestEvent::Done(TestOutcome {
                ok: false,
                idle_supported: false,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                error: Some(msg),
            }));
            return;
        }
    }

    // Step 2 + 3: IMAP LOGIN & CAPABILITY
    let s2 = Instant::now();
    let _ =
        tx.send(TestEvent::Step { index: 2, step: Step::new("IMAP LOGIN", &settings.username, StepStatus::Pending, "authenticating", 0) });
    let idle_supported = match tester.imap_auth_and_caps(&settings, &password).await {
        Ok(info) => {
            let ms = s2.elapsed().as_millis() as u64;
            let _ = tx
                .send(TestEvent::Step { index: 2, step: Step::new("IMAP LOGIN", &settings.username, StepStatus::Ok, "authenticated", ms) });
            let (val, det) = if info.idle { ("IDLE supported", "push ready") } else { ("IMAP4rev1", "polling") };
            let _ = tx.send(TestEvent::Step { index: 3, step: Step::new("IMAP CAPABILITY", val, StepStatus::Ok, det, ms) });
            info.idle
        }
        Err(e) => {
            let ms = s2.elapsed().as_millis() as u64;
            let msg = e.to_string();
            let _ =
                tx.send(TestEvent::Step { index: 2, step: Step::new("IMAP LOGIN", short_error(&e), StepStatus::Fail, "auth failed", ms) });
            let _ = tx.send(TestEvent::Step { index: 3, step: Step::new("IMAP CAPABILITY", "skipped", StepStatus::Skip, "skipped", 0) });
            let _ = tx.send(TestEvent::Step { index: 4, step: Step::new("SMTP AUTH", &smtp_addr, StepStatus::Skip, "skipped", 0) });
            let _ = tx.send(TestEvent::Done(TestOutcome {
                ok: false,
                idle_supported: false,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                error: Some(msg),
            }));
            return;
        }
    };

    // Step 4: SMTP AUTH
    let s4 = Instant::now();
    let _ = tx.send(TestEvent::Step { index: 4, step: Step::new("SMTP AUTH", &smtp_addr, StepStatus::Pending, "checking", 0) });
    match tester.smtp_test(&settings, &password).await {
        Ok(tls_label) => {
            let ms = s4.elapsed().as_millis() as u64;
            let _ = tx.send(TestEvent::Step { index: 4, step: Step::new("SMTP AUTH", &smtp_addr, StepStatus::Ok, tls_label, ms) });
            let _ = tx.send(TestEvent::Done(TestOutcome {
                ok: true,
                idle_supported,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                error: None,
            }));
        }
        Err(e) => {
            let ms = s4.elapsed().as_millis() as u64;
            let msg = e.to_string();
            let _ =
                tx.send(TestEvent::Step { index: 4, step: Step::new("SMTP AUTH", short_error(&e), StepStatus::Fail, "SMTP failed", ms) });
            let _ = tx.send(TestEvent::Done(TestOutcome {
                ok: false,
                idle_supported,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                error: Some(msg),
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::collections::HashMap;

    use futures::StreamExt;

    use super::*;

    struct FakeResolver {
        srv: HashMap<String, Vec<dns::Srv>>,
        mx: HashMap<String, Vec<dns::Mx>>,
    }

    #[async_trait]
    impl Resolver for FakeResolver {
        async fn srv(&self, name: &str) -> Result<Vec<dns::Srv>> {
            Ok(self.srv.get(name).cloned().unwrap_or_default())
        }

        async fn mx(&self, domain: &str) -> Result<Vec<dns::Mx>> {
            Ok(self.mx.get(domain).cloned().unwrap_or_default())
        }
    }

    struct FakeFetcher(HashMap<String, String>);

    #[async_trait]
    impl Fetcher for FakeFetcher {
        async fn get_text(&self, url: &str) -> Result<Option<String>> {
            Ok(self.0.get(url).cloned())
        }
    }

    struct FakeProbe(Result<ProbeInfo>);

    #[async_trait]
    impl ImapProbe for FakeProbe {
        async fn probe_capabilities(&self, _ep: &Endpoint) -> Result<ProbeInfo> {
            match &self.0 {
                Ok(i) => Ok(i.clone()),
                Err(e) => Err(Error::Other(e.to_string())),
            }
        }
    }

    struct FakeTester {
        resolve: std::result::Result<String, String>,
        tls: std::result::Result<String, String>,
        auth: std::result::Result<ProbeInfo, String>,
        smtp: std::result::Result<String, String>,
    }

    #[async_trait]
    impl ConnectionTester for FakeTester {
        async fn resolve(&self, _host: &str, _port: u16) -> Result<String> {
            self.resolve.clone().map_err(Error::Other)
        }
        async fn imap_tls(&self, ep: &Endpoint) -> Result<String> {
            self.tls.clone().map_err(|detail| Error::Tls { host: ep.host.clone(), detail })
        }
        async fn imap_auth_and_caps(&self, settings: &ImapSettings, _password: &str) -> Result<ProbeInfo> {
            self.auth.clone().map_err(|_| Error::Login(settings.username.clone()))
        }
        async fn smtp_test(&self, _settings: &ImapSettings, _password: &str) -> Result<String> {
            self.smtp.clone().map_err(Error::Smtp)
        }
    }

    fn dns_fixture(name: &str) -> dns::Response {
        let raw = std::fs::read(format!("{}/tests/fixtures/dns/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        dns::parse(&raw).unwrap()
    }

    fn xml_fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/autoconfig/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[tokio::test]
    async fn discovers_fastmail_from_captured_srv_and_mx_fixtures() {
        let mut srv = HashMap::new();
        srv.insert("_imaps._tcp.alexrivera.example".into(), dns::srv_records(&dns_fixture("srv-imaps-fastmail.bin")));
        srv.insert("_submissions._tcp.alexrivera.example".into(), dns::srv_records(&dns_fixture("srv-submissions-fastmail.bin")));
        let mut mx = HashMap::new();
        mx.insert("alexrivera.example".into(), dns::mx_records(&dns_fixture("mx-fastmail.bin")));

        let resolver = Arc::new(FakeResolver { srv, mx });
        let fetcher = Arc::new(FakeFetcher(HashMap::new()));
        let probe = Arc::new(FakeProbe(Ok(ProbeInfo {
            tls_label: "TLS 1.3".into(),
            idle: true,
            capabilities: vec!["IMAP4REV1".into(), "IDLE".into()],
        })));

        let events: Vec<DiscoverEvent> = discover_with("me@alexrivera.example", resolver, fetcher, probe).collect().await;

        let mx_hint = events.iter().find_map(|e| match e {
            DiscoverEvent::MxHint { provider, hint } => Some((provider.clone(), hint.clone())),
            _ => None,
        });
        assert_eq!(mx_hint, Some((Some("Fastmail".into()), "MX records matched Fastmail (in1-smtp.messagingengine.com)".into())));

        let done = events
            .iter()
            .find_map(|e| match e {
                DiscoverEvent::Done(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(done.source, Some(DiscoverySource::Srv));
        assert!(done.tls_verified);
        assert!(done.idle_supported);
        let st = done.settings.unwrap();
        assert_eq!(st.imap, Endpoint::new("imap.fastmail.com", 993, Security::Tls));
        assert_eq!(st.smtp, Endpoint::new("smtp.fastmail.com", 465, Security::Tls));
        assert_eq!(st.username, "me@alexrivera.example");
    }

    #[tokio::test]
    async fn discovers_from_autoconfig_xml_before_srv() {
        let mut urls = HashMap::new();
        urls.insert(
            "https://autoconfig.northwind.example/mail/config-v1.1.xml?emailaddress=billing%40northwind.example".into(),
            xml_fixture("starttls.xml"),
        );
        let resolver = Arc::new(FakeResolver { srv: HashMap::new(), mx: HashMap::new() });
        let fetcher = Arc::new(FakeFetcher(urls));
        let probe =
            Arc::new(FakeProbe(Ok(ProbeInfo { tls_label: "STARTTLS".into(), idle: false, capabilities: vec!["IMAP4REV1".into()] })));

        let events: Vec<DiscoverEvent> = discover_with("billing@northwind.example", resolver, fetcher, probe).collect().await;
        let done = events
            .iter()
            .find_map(|e| match e {
                DiscoverEvent::Done(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(done.source, Some(DiscoverySource::Autoconfig));
        assert_eq!(done.provider_name.as_deref(), Some("Northwind"));
        assert!(!done.idle_supported);
        let st = done.settings.unwrap();
        assert_eq!(st.imap, Endpoint::new("imap.northwind.example", 143, Security::StartTls));
        assert_eq!(st.smtp, Endpoint::new("smtp.northwind.example", 587, Security::StartTls));
        assert_eq!(st.username, "billing");
    }

    #[tokio::test]
    async fn falls_back_to_host_guesses_when_srv_has_no_records() {
        let none = dns_fixture("srv-none.bin");
        assert!(dns::srv_records(&none).is_empty());
        let resolver = Arc::new(FakeResolver { srv: HashMap::new(), mx: HashMap::new() });
        let fetcher = Arc::new(FakeFetcher(HashMap::new()));
        let probe = Arc::new(FakeProbe(Err(Error::Timeout("imap.fernhill.example".into()))));

        let events: Vec<DiscoverEvent> = discover_with("support@fernhill.example", resolver, fetcher, probe).collect().await;
        let done = events
            .iter()
            .find_map(|e| match e {
                DiscoverEvent::Done(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(done.source, Some(DiscoverySource::Guess));
        assert!(!done.tls_verified);
        let st = done.settings.unwrap();
        assert_eq!(st.imap, Endpoint::new("imap.fernhill.example", 993, Security::Tls));
        assert_eq!(st.smtp, Endpoint::new("smtp.fernhill.example", 465, Security::Tls));
    }

    #[tokio::test]
    async fn test_connection_streams_all_passing_steps() {
        let settings = ImapSettings::guess("me@fastmail.com").unwrap();
        let tester = Arc::new(FakeTester {
            resolve: Ok("103.168.172.60".into()),
            tls: Ok("TLS 1.3".into()),
            auth: Ok(ProbeInfo { tls_label: "TLS 1.3".into(), idle: true, capabilities: vec!["IDLE".into()] }),
            smtp: Ok("TLS".into()),
        });
        let events: Vec<TestEvent> = test_with(settings, "app-pw".into(), tester).collect().await;
        let done = events
            .iter()
            .find_map(|e| match e {
                TestEvent::Done(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap();
        assert!(done.ok);
        assert!(done.idle_supported);
        assert!(done.error.is_none());
        let ok_labels: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                TestEvent::Step { step, .. } if step.status == StepStatus::Ok => Some(step.label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(ok_labels, vec!["DNS RESOLVE", "IMAP TLS", "IMAP LOGIN", "IMAP CAPABILITY", "SMTP AUTH"]);
    }

    #[tokio::test]
    async fn test_connection_reports_auth_failure_and_skips_smtp() {
        let settings = ImapSettings::guess("me@fastmail.com").unwrap();
        let tester = Arc::new(FakeTester {
            resolve: Ok("103.168.172.60".into()),
            tls: Ok("TLS".into()),
            auth: Err("bad password".into()),
            smtp: Ok("TLS".into()),
        });
        let events: Vec<TestEvent> = test_with(settings, "wrong".into(), tester).collect().await;
        let done = events
            .iter()
            .find_map(|e| match e {
                TestEvent::Done(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap();
        assert!(!done.ok);
        assert!(done.error.as_deref().unwrap().contains("refused the password"));
        let failed: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                TestEvent::Step { step, .. } if step.status == StepStatus::Fail => Some(step.label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(failed, vec!["IMAP LOGIN"]);
    }
}
