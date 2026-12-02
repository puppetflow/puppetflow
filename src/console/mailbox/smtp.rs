use std::collections::HashMap;
use std::io;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use indexmap::IndexMap;
use laravel::config::Section;
use laravel::console::{Console, command};
use laravel::task;
use regex::Regex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use super::message::{self, MimeLimitExceeded};
use super::{Recipient, recipient};
use crate::config::app::AppSettings;
use crate::config::puppetflow::{MailboxSmtp, Puppetflow};
use crate::console::numeric_option;
use crate::proprietary::services::licensing::guard;
use crate::services::mailbox::ingestion::{self, IncomingEmail};
use crate::services::mailbox::starttls;
use crate::services::storage::filesystem::random_hex;

static EHLO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^EHLO(?:\s+\S.*)?$").expect("valid regex"));
static HELO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^HELO(?:\s+\S.*)?$").expect("valid regex"));
static ANGLE_ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<([^>]*)>").expect("valid regex"));
static HOSTNAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9](?:[a-z0-9.-]{0,251}[a-z0-9])?$").expect("valid regex"));

/// Start the SMTP server for receiving mailbox emails
#[command("mailbox:serve", long_running)]
pub async fn serve(
    /// SMTP listen port
    #[arg(long, default_value = "2525")]
    port: String,
    config: Section<Puppetflow>,
    console: &mut Console,
) -> laravel::Result<u8> {
    if let Err(error) = guard::ensure("mailbox SMTP server").await {
        console.error(error.to_string());

        return Ok(1);
    }

    let port = numeric_option(&port).unwrap_or(config.mailbox_smtp_port);
    let configured_hostname = config.mailbox_smtp.hostname.trim();
    let hostname = if configured_hostname.is_empty() {
        hostname::get()
            .ok()
            .and_then(|name| name.into_string().ok())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "localhost".to_owned())
    } else {
        configured_hostname.to_lowercase()
    };
    if !HOSTNAME.is_match(&hostname) {
        console.error("MAILBOX_SMTP_HOSTNAME must be a valid DNS hostname.");

        return Ok(1);
    }

    let starttls = &config.mailbox_smtp.starttls;
    let tls = if starttls.enabled {
        let acceptor = starttls::validate_certificate(&starttls.certificate_path, &starttls.private_key_path)
            .and_then(|()| starttls::acceptor(&starttls.certificate_path, &starttls.private_key_path));
        match acceptor {
            Ok(acceptor) => Some(acceptor),
            Err(error) => {
                console.error(error.to_string());

                return Ok(1);
            }
        }
    } else {
        None
    };

    let port = u16::try_from(port).map_err(|_| laravel::Error::msg(format!("Invalid SMTP port {port}.")))?;
    let listener = TcpListener::bind(("0.0.0.0", port)).await?;
    console.info(format!("[{}] SMTP server listening on 0.0.0.0:{port}", now()));

    let shutdown = console.trap_shutdown()?;
    let (logs, mut received_logs) = mpsc::unbounded_channel();
    let server = Arc::new(Server {
        hostname,
        limits: Limits::from(&config.mailbox_smtp),
        tls,
        counters: Mutex::default(),
        logs,
    });

    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => accept(&server, stream, peer.ip().to_string()),
                Err(error) => log(console, Level::Error, &format!("Server error: {error}")),
            },
            Some((level, message)) = received_logs.recv() => log(console, level, &message),
            () = shutdown.wait() => {
                log(console, Level::Info, "Received shutdown signal, stopping.");
                break;
            }
        }
    }

    Ok(0)
}

fn accept(server: &Arc<Server>, mut stream: TcpStream, ip: String) {
    if !server.admit(&ip) {
        task::spawn(async move {
            let _ = stream.write_all(b"421 Too many connections, try again later\r\n").await;
            let _ = stream.shutdown().await;
        });

        return;
    }

    let server = Arc::clone(server);
    task::spawn(async move {
        let mut session = Session::new(Arc::clone(&server), stream);
        if session.run().await.is_err() {
            server.log(
                Level::Warn,
                format!("Connection {} closed after a transport error.", session.id),
            );
        }
        session.release_data_budget();
        server.leave(&ip);
    });
}

#[derive(Clone, Copy)]
enum Level {
    Info,
    Warn,
    Error,
}

fn log(console: &mut Console, level: Level, message: &str) {
    let timestamp = now();
    match level {
        Level::Error => console.error(format!("[{timestamp}] [ERROR] {message}")),
        Level::Warn => console.warn(format!("[{timestamp}] [WARN] {message}")),
        Level::Info => console.line(format!("[{timestamp}] [INFO] {message}")),
    }
}

fn now() -> String {
    let now = laravel::now();
    let config = laravel::config();
    let timezone = &config.section::<AppSettings>().timezone;

    now.in_tz(timezone)
        .unwrap_or(now)
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string()
}

struct Limits {
    max_data_bytes: usize,
    max_header_bytes: usize,
    max_recipients: usize,
    max_command_bytes: usize,
    idle_timeout: Duration,
    data_timeout: Duration,
    max_aggregate_data_bytes: usize,
    max_mime_depth: i64,
    max_mime_parts: i64,
    max_connections: usize,
    max_connections_per_ip: usize,
    tls_required: bool,
    tls_handshake_timeout_seconds: u64,
}

impl From<&MailboxSmtp> for Limits {
    fn from(smtp: &MailboxSmtp) -> Self {
        let at_least = |value: i64, minimum: i64| value.max(minimum) as usize;
        let max_data_bytes = at_least(smtp.max_data_bytes, 1024);

        Self {
            max_data_bytes,
            max_header_bytes: at_least(smtp.max_header_bytes, 1024),
            max_recipients: at_least(smtp.max_recipients, 1),
            max_command_bytes: at_least(smtp.max_command_bytes, 256),
            idle_timeout: Duration::from_secs(at_least(smtp.idle_timeout_seconds, 5) as u64),
            data_timeout: Duration::from_secs(at_least(smtp.data_timeout_seconds, 5) as u64),
            max_aggregate_data_bytes: at_least(smtp.max_aggregate_data_bytes, max_data_bytes as i64),
            max_mime_depth: smtp.max_mime_depth.max(1),
            max_mime_parts: smtp.max_mime_parts.max(1),
            max_connections: at_least(smtp.max_connections, 1),
            max_connections_per_ip: at_least(smtp.max_connections_per_ip, 1),
            tls_required: smtp.starttls.required,
            tls_handshake_timeout_seconds: at_least(smtp.starttls.handshake_timeout_seconds, 1) as u64,
        }
    }
}

struct Server {
    hostname: String,
    limits: Limits,
    tls: Option<TlsAcceptor>,
    counters: Mutex<Counters>,
    logs: mpsc::UnboundedSender<(Level, String)>,
}

#[derive(Default)]
struct Counters {
    active_connections: usize,
    connections_by_ip: HashMap<String, usize>,
    buffered_data_bytes: usize,
}

impl Server {
    fn admit(&self, ip: &str) -> bool {
        let mut counters = self.counters.lock().expect("the SMTP counters lock");
        let from_ip = counters.connections_by_ip.get(ip).copied().unwrap_or(0);
        if counters.active_connections >= self.limits.max_connections || from_ip >= self.limits.max_connections_per_ip {
            return false;
        }

        counters.active_connections += 1;
        counters.connections_by_ip.insert(ip.to_owned(), from_ip + 1);

        true
    }

    fn leave(&self, ip: &str) {
        let mut counters = self.counters.lock().expect("the SMTP counters lock");
        counters.active_connections = counters.active_connections.saturating_sub(1);
        let remaining = counters
            .connections_by_ip
            .get(ip)
            .copied()
            .unwrap_or(1)
            .saturating_sub(1);
        if remaining == 0 {
            counters.connections_by_ip.remove(ip);
        } else {
            counters.connections_by_ip.insert(ip.to_owned(), remaining);
        }
    }

    fn reserve_data_bytes(&self, bytes: usize) -> bool {
        let mut counters = self.counters.lock().expect("the SMTP counters lock");
        if counters.buffered_data_bytes + bytes > self.limits.max_aggregate_data_bytes {
            return false;
        }
        counters.buffered_data_bytes += bytes;

        true
    }

    fn release_data_bytes(&self, bytes: usize) {
        let mut counters = self.counters.lock().expect("the SMTP counters lock");
        counters.buffered_data_bytes = counters.buffered_data_bytes.saturating_sub(bytes);
    }

    fn log(&self, level: Level, message: String) {
        let _ = self.logs.send((level, message));
    }
}

enum Transport {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
    Closed,
}

impl Transport {
    async fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.read(buffer).await,
            Self::Tls(stream) => stream.read(buffer).await,
            Self::Closed => Ok(0),
        }
    }

    async fn write(&mut self, data: &[u8]) -> io::Result<()> {
        match self {
            Self::Plain(stream) => stream.write_all(data).await,
            Self::Tls(stream) => {
                stream.write_all(data).await?;
                stream.flush().await
            }
            Self::Closed => Ok(()),
        }
    }

    async fn shutdown(&mut self) {
        let _ = match self {
            Self::Plain(stream) => stream.shutdown().await,
            Self::Tls(stream) => stream.shutdown().await,
            Self::Closed => Ok(()),
        };
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Greeting {
    Helo,
    Ehlo,
}

/// Whether the session continues after handling the buffered input.
#[derive(PartialEq, Eq)]
enum Next {
    Read,
    Close,
}

struct Session {
    server: Arc<Server>,
    id: String,
    transport: Transport,
    from: Option<String>,
    mail_from_set: bool,
    recipients: IndexMap<String, Recipient>,
    data_mode: bool,
    data_reserved_bytes: usize,
    buffer: Vec<u8>,
    greeting: Option<Greeting>,
    tls_active: bool,
}

impl Session {
    fn new(server: Arc<Server>, stream: TcpStream) -> Self {
        Self {
            server,
            id: random_hex(8)[..12].to_owned(),
            transport: Transport::Plain(stream),
            from: None,
            mail_from_set: false,
            recipients: IndexMap::new(),
            data_mode: false,
            data_reserved_bytes: 0,
            buffer: Vec::new(),
            greeting: None,
            tls_active: false,
        }
    }

    async fn run(&mut self) -> io::Result<()> {
        let banner = format!("220 {} ESMTP Puppetflow Mailbox\r\n", self.server.hostname);
        self.transport.write(banner.as_bytes()).await?;

        let mut chunk = vec![0; 16 * 1024];
        loop {
            if self.handle_buffer().await? == Next::Close {
                return Ok(());
            }

            let timeout = if self.data_mode {
                self.server.limits.data_timeout
            } else {
                self.server.limits.idle_timeout
            };
            match tokio::time::timeout(timeout, self.transport.read(&mut chunk)).await {
                Err(_) => {
                    self.end("421 Connection timed out\r\n").await?;

                    return Ok(());
                }
                Ok(Ok(0)) => return Ok(()),
                Ok(Ok(read)) => self.buffer.extend_from_slice(&chunk[..read]),
                Ok(Err(error)) => return Err(error),
            }
        }
    }

    async fn handle_buffer(&mut self) -> io::Result<Next> {
        while !self.buffer.is_empty() {
            let next = if self.data_mode {
                self.handle_data().await?
            } else {
                self.handle_command().await?
            };
            if let Some(next) = next {
                return Ok(next);
            }
        }

        Ok(Next::Read)
    }

    /// Handles a complete message in the buffer. `None` continues with the rest of the buffer.
    async fn handle_data(&mut self) -> io::Result<Option<Next>> {
        let server = Arc::clone(&self.server);
        let limits = &server.limits;
        let unreserved = self.buffer.len().saturating_sub(self.data_reserved_bytes);
        if unreserved > 0 {
            if !self.server.reserve_data_bytes(unreserved) {
                self.release_data_budget();
                self.end("452 Insufficient system storage\r\n").await?;

                return Ok(Some(Next::Close));
            }
            self.data_reserved_bytes += unreserved;
        }

        let raw = if self.buffer.starts_with(b".\r\n") {
            self.buffer.drain(..3);
            Vec::new()
        } else {
            let Some(terminator) = message::find(&self.buffer, b"\r\n.\r\n") else {
                if self.buffer.len() > limits.max_data_bytes + 5 {
                    self.end("552 Message exceeds fixed maximum message size\r\n").await?;

                    return Ok(Some(Next::Close));
                }

                return Ok(Some(Next::Read));
            };
            let raw = self.buffer[..terminator + 2].to_vec();
            self.buffer.drain(..terminator + 5);
            raw
        };
        self.data_mode = false;

        if raw.len() > limits.max_data_bytes {
            self.write("552 Message exceeds fixed maximum message size\r\n").await?;
            self.reset_envelope();

            return Ok(None);
        }
        let raw = message::dot_unstuff(&raw);
        if message::header_length(&raw) > limits.max_header_bytes {
            self.write("552 Message headers exceed fixed maximum size\r\n").await?;
            self.reset_envelope();

            return Ok(None);
        }

        let reply = match self.process_email(&raw).await {
            Ok(true) => "250 OK message accepted\r\n",
            Ok(false) => "250 OK message stored without active delivery\r\n",
            Err(Failure::MimeLimitExceeded) => "552 Message MIME structure exceeds fixed limits\r\n",
            Err(Failure::Delivery) => {
                self.server.log(
                    Level::Error,
                    format!("Delivery failed for connection {}; sender may retry.", self.id),
                );
                "451 Temporary local delivery failure\r\n"
            }
        };
        self.write(reply).await?;
        self.reset_envelope();

        Ok(None)
    }

    /// Handles a complete command line in the buffer. `None` continues with the rest of the buffer.
    async fn handle_command(&mut self) -> io::Result<Option<Next>> {
        let max_command_bytes = self.server.limits.max_command_bytes;
        let Some(line_end) = message::find(&self.buffer, b"\r\n") else {
            if self.buffer.len() > max_command_bytes {
                self.end("500 Command line too long\r\n").await?;

                return Ok(Some(Next::Close));
            }

            return Ok(Some(Next::Read));
        };
        if line_end > max_command_bytes {
            self.end("500 Command line too long\r\n").await?;

            return Ok(Some(Next::Close));
        }

        let line = String::from_utf8_lossy(&self.buffer[..line_end])
            .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
            .to_owned();
        self.buffer.drain(..line_end + 2);
        if line.is_empty() {
            return Ok(None);
        }
        let upper = line.to_ascii_uppercase();

        if EHLO.is_match(&line) {
            self.greeting = Some(Greeting::Ehlo);
            self.reset_envelope();
            let mut capabilities = vec![
                format!("250-{} Hello", self.server.hostname),
                format!("250-SIZE {}", self.server.limits.max_data_bytes),
            ];
            if self.server.tls.is_some() && !self.tls_active {
                capabilities.push("250-STARTTLS".to_owned());
            }
            capabilities.push("250 OK".to_owned());
            self.write(&format!("{}\r\n", capabilities.join("\r\n"))).await?;
        } else if HELO.is_match(&line) {
            self.greeting = Some(Greeting::Helo);
            self.reset_envelope();
            self.write(&format!("250 {} Hello\r\n", self.server.hostname)).await?;
        } else if upper.starts_with("STARTTLS") {
            return self.start_tls(&upper).await;
        } else if upper.starts_with("MAIL FROM:") {
            if self.greeting.is_none() {
                self.write("503 HELO or EHLO required\r\n").await?;
            } else if self.server.limits.tls_required && !self.tls_active {
                self.write("530 Must issue a STARTTLS command first\r\n").await?;
            } else {
                self.reset_envelope();
                self.from = extract_address(&line);
                self.mail_from_set = true;
                self.write("250 OK\r\n").await?;
            }
        } else if upper.starts_with("RCPT TO:") {
            if !self.mail_from_set {
                self.write("503 MAIL command required\r\n").await?;

                return Ok(None);
            }
            if self.recipients.len() >= self.server.limits.max_recipients {
                self.write("452 Too many recipients\r\n").await?;

                return Ok(None);
            }

            let validated = match extract_address(&line) {
                Some(address) => match recipient(&address).await {
                    Ok(validated) => validated,
                    Err(error) => {
                        laravel::report(error);

                        return Ok(Some(Next::Close));
                    }
                },
                None => None,
            };
            match validated {
                Some(validated) => {
                    let key = format!("{}|{}", validated.mailbox_id, validated.address.to_lowercase());
                    self.recipients.insert(key, validated);
                    self.write("250 OK\r\n").await?;
                }
                None => self.write("550 Mailbox not found\r\n").await?,
            }
        } else if upper == "DATA" {
            if !self.mail_from_set {
                self.write("503 MAIL command required\r\n").await?;
            } else if self.recipients.is_empty() {
                self.write("554 No valid recipients\r\n").await?;
            } else {
                self.data_mode = true;
                self.write("354 Start mail input; end with <CRLF>.<CRLF>\r\n").await?;
            }
        } else if upper == "QUIT" {
            self.end("221 Bye\r\n").await?;

            return Ok(Some(Next::Close));
        } else if upper == "RSET" {
            self.reset_envelope();
            self.write("250 OK\r\n").await?;
        } else if upper == "NOOP" {
            self.write("250 OK\r\n").await?;
        } else {
            self.write("502 Command not implemented\r\n").await?;
        }

        Ok(None)
    }

    async fn start_tls(&mut self, upper: &str) -> io::Result<Option<Next>> {
        let Some(acceptor) = self.server.tls.clone() else {
            self.write("502 Command not implemented\r\n").await?;

            return Ok(None);
        };
        if upper != "STARTTLS" {
            self.write("501 Syntax: STARTTLS\r\n").await?;
        } else if self.tls_active {
            self.write("503 TLS already active\r\n").await?;
        } else if self.greeting != Some(Greeting::Ehlo) {
            self.write("503 EHLO required before STARTTLS\r\n").await?;
        } else if self.mail_from_set || !self.recipients.is_empty() {
            self.write("503 STARTTLS not permitted during a mail transaction\r\n")
                .await?;
        } else if !self.buffer.is_empty() {
            self.end("554 Pipelining not permitted with STARTTLS\r\n").await?;

            return Ok(Some(Next::Close));
        } else {
            self.greeting = None;
            self.reset_envelope();
            self.write("220 Ready to start TLS\r\n").await?;

            let Transport::Plain(stream) = std::mem::replace(&mut self.transport, Transport::Closed) else {
                return Ok(Some(Next::Close));
            };
            let server = Arc::clone(&self.server);
            let limits = &server.limits;
            let handshake = starttls::enable(&acceptor, stream, limits.tls_handshake_timeout_seconds);
            match tokio::time::timeout(limits.idle_timeout, handshake).await {
                Ok(Ok(stream)) => {
                    self.transport = Transport::Tls(Box::new(stream));
                    self.tls_active = true;
                    self.greeting = None;
                    self.buffer.clear();
                    self.reset_envelope();

                    return Ok(Some(Next::Read));
                }
                Ok(Err(error)) => {
                    self.server.log(
                        Level::Warn,
                        format!("STARTTLS failed for connection {}: {error}", self.id),
                    );

                    return Ok(Some(Next::Close));
                }
                Err(_) => return Ok(Some(Next::Close)),
            }
        }

        Ok(None)
    }

    async fn process_email(&self, raw: &[u8]) -> Result<bool, Failure> {
        let limits = &self.server.limits;
        let parsed = message::parse(raw, limits.max_mime_depth, limits.max_mime_parts)?;

        self.server.log(
            Level::Info,
            format!(
                "Processing email: size={}B recipients={}",
                raw.len(),
                self.recipients.len()
            ),
        );

        let content_identity = String::from_utf8_lossy(raw);
        let headers = serde_json::Value::Object(parsed.headers);
        let mut delivered = false;
        for recipient in self.recipients.values() {
            let ingested = ingestion::ingest(
                &recipient.mailbox_id,
                parsed.message_id.as_deref(),
                &content_identity,
                IncomingEmail {
                    from_address: self.from.clone().unwrap_or_else(|| "unknown".to_owned()),
                    to_address: recipient.address.clone(),
                    subject: parsed.subject.clone(),
                    date: parsed.date,
                    headers: Some(headers.clone()),
                    text_body: Some(parsed.text_body.clone()),
                    html_body: Some(parsed.html_body.clone()),
                    raw_size: raw.len() as i64,
                    received_at: Some(laravel::now().timestamp()),
                },
            )
            .await
            .map_err(|_| Failure::Delivery)?;
            delivered = ingested.delivered || delivered;
        }

        Ok(delivered)
    }

    async fn write(&mut self, reply: &str) -> io::Result<()> {
        self.transport.write(reply.as_bytes()).await
    }

    async fn end(&mut self, reply: &str) -> io::Result<()> {
        self.transport.write(reply.as_bytes()).await?;
        self.transport.shutdown().await;

        Ok(())
    }

    fn reset_envelope(&mut self) {
        self.release_data_budget();
        self.from = None;
        self.mail_from_set = false;
        self.recipients.clear();
        self.data_mode = false;
    }

    fn release_data_budget(&mut self) {
        self.server.release_data_bytes(self.data_reserved_bytes);
        self.data_reserved_bytes = 0;
    }
}

enum Failure {
    MimeLimitExceeded,
    Delivery,
}

impl From<MimeLimitExceeded> for Failure {
    fn from(_: MimeLimitExceeded) -> Self {
        Self::MimeLimitExceeded
    }
}

fn extract_address(line: &str) -> Option<String> {
    if let Some(captures) = ANGLE_ADDRESS.captures(line) {
        return Some(captures[1].to_owned()).filter(|address| !address.is_empty());
    }

    let address = line.split_once(':').map_or(line, |(_, address)| address).trim();

    Some(address.to_owned()).filter(|address| !address.is_empty())
}
