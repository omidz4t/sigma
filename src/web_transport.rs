use std::{collections::BTreeSet, time::Duration};

use base64::{Engine, engine::general_purpose::STANDARD};
use deltachat::{
    config::Config,
    context::Context,
    login_param::EnteredLoginParam,
    provider::Socket,
    qr::{LoginOptions, Qr, check_qr},
};
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufStream},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};

use crate::{Result, cli::Args, handlers::init::MailSecurityOptions};

const CONFIG: &str = "ui.sigma.web_transport";
const LOOPBACK: &str = "127.0.0.1";
const MAX_MAIL: usize = 32 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
struct Settings {
    origin: String,
    address: String,
    password: String,
    imap: Option<u16>,
    smtp: Option<u16>,
    #[serde(default)]
    skip_tls_verification: bool,
}

#[derive(Clone)]
struct Api {
    client: Client,
    origin: Url,
    address: String,
    password: String,
}

impl Api {
    fn new(
        origin: Url,
        address: String,
        password: String,
        skip_tls_verification: bool,
    ) -> Result<Self> {
        if origin.scheme() != "https"
            || !origin.username().is_empty()
            || origin.password().is_some()
        {
            return Err("web transport requires an HTTPS origin".into());
        }
        let client = Client::builder()
            .no_proxy()
            .danger_accept_invalid_certs(skip_tls_verification)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            client,
            origin,
            address,
            password,
        })
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        // All callers pass static paths or paths ending with a numeric UID.
        let mut url = self.origin.clone();
        url.set_path(path);
        let request = self.client.request(method, url);
        if self.address.is_empty() {
            request
        } else {
            request
                .header("X-Email", &self.address)
                .header("X-Password", &self.password)
        }
    }

    async fn send(&self, recipients: &[String], message: &str) -> Result<StatusCode> {
        #[derive(Serialize)]
        struct Mail<'a> {
            from: &'a str,
            to: &'a [String],
            body: &'a str,
        }
        Ok(self
            .request(reqwest::Method::POST, "/websmtp/send")
            .json(&Mail {
                from: &self.address,
                to: recipients,
                body: message,
            })
            .send()
            .await?
            .status())
    }

    async fn messages(&self, since: u32) -> Result<Vec<Summary>> {
        let mut messages: Vec<Summary> = self
            .request(reqwest::Method::GET, "/webimap/messages")
            .query(&[("since_uid", since)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        messages.sort_unstable_by_key(|message| message.uid);
        Ok(messages)
    }

    async fn fetch(&self, uid: u32) -> Result<String> {
        #[derive(Deserialize)]
        struct Message {
            body: String,
        }
        let message: Message = self
            .request(reqwest::Method::GET, &format!("/webimap/message/{uid}"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(message.body)
    }

    async fn delete(&self, uid: u32) -> Result<()> {
        let status = self
            .request(reqwest::Method::DELETE, &format!("/webimap/message/{uid}"))
            .send()
            .await?
            .status();
        if !status.is_success() && status != StatusCode::NOT_FOUND {
            return Err(format!("WebIMAP delete returned HTTP {status}").into());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Summary {
    uid: u32,
    size: usize,
}

pub(crate) struct Bridge(Vec<JoinHandle<()>>);

impl Drop for Bridge {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

fn serve(listener: TcpListener, api: Api, login_secret: String, imap: bool) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut sessions = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept(), if sessions.len() < 16 => {
                    let Ok((socket, _)) = accepted else { break };
                    let api = api.clone();
                    let secret = login_secret.clone();
                    sessions.spawn(async move {
                        let mut session = BufStream::new(socket);
                        if imap {
                            let _ = serve_imap(&mut session, &api, &secret).await;
                        } else {
                            let _ = serve_smtp(&mut session, &api, &secret).await;
                        }
                    });
                }
                _ = sessions.join_next(), if !sessions.is_empty() => {}
            }
        }
    })
}

async fn line(io: &mut BufStream<TcpStream>, buffer: &mut String) -> Result<bool> {
    buffer.clear();
    Ok(io.read_line(buffer).await? != 0)
}

async fn reply(io: &mut BufStream<TcpStream>, response: &str) -> Result<()> {
    io.write_all(response.as_bytes()).await?;
    io.flush().await?;
    Ok(())
}

async fn serve_smtp(io: &mut BufStream<TcpStream>, api: &Api, secret: &str) -> Result<()> {
    reply(io, "220 localhost SMTP bridge\r\n").await?;
    let mut input = String::new();
    let mut authenticated = false;
    let mut sender = false;
    let mut recipients = Vec::new();
    while line(io, &mut input).await? {
        let (command, argument) = input
            .trim_end()
            .split_once(' ')
            .unwrap_or((input.trim_end(), ""));
        let response = match command.to_ascii_uppercase().as_str() {
            "EHLO" => "250-localhost\r\n250-AUTH PLAIN\r\n250-SMTPUTF8\r\n250 8BITMIME\r\n",
            "AUTH" => {
                let Some(encoded) = argument.strip_prefix("PLAIN ") else {
                    reply(io, "504 Authentication mechanism unsupported\r\n").await?;
                    continue;
                };
                let decoded = STANDARD.decode(encoded).unwrap_or_default();
                authenticated = decoded.rsplit(|&byte| byte == 0).next() == Some(secret.as_bytes());
                if authenticated {
                    "235 Authenticated\r\n"
                } else {
                    "535 Authentication failed\r\n"
                }
            }
            "MAIL" if authenticated => {
                sender = true;
                recipients.clear();
                "250 Sender accepted\r\n"
            }
            "RCPT" if sender => {
                if let Some((_, address)) = argument.split_once('<')
                    && let Some((address, _)) = address.split_once('>')
                    && !address.is_empty()
                {
                    recipients.push(address.to_owned());
                    "250 Recipient accepted\r\n"
                } else {
                    "501 Invalid recipient\r\n"
                }
            }
            "DATA" if !recipients.is_empty() => {
                reply(io, "354 End mail with <CRLF>.<CRLF>\r\n").await?;
                let mut message = String::new();
                let mut too_large = false;
                loop {
                    if !line(io, &mut input).await? {
                        return Ok(());
                    }
                    if matches!(input.as_str(), ".\r\n" | ".\n") {
                        break;
                    }
                    let data = if input.starts_with("..") {
                        &input[1..]
                    } else {
                        &input
                    };
                    too_large |= message.len() + data.len() > MAX_MAIL;
                    if !too_large {
                        message.push_str(data);
                    }
                }
                let result = if too_large {
                    "552 Message exceeds bridge limit\r\n"
                } else {
                    match api.send(&recipients, &message).await {
                        Ok(status) if status.is_success() => "250 Accepted by WebSMTP\r\n",
                        Ok(status) if status == StatusCode::TOO_MANY_REQUESTS => {
                            "451 WebSMTP rate limit\r\n"
                        }
                        Ok(status) if status.is_client_error() => {
                            "554 WebSMTP rejected submission\r\n"
                        }
                        _ => "451 WebSMTP unavailable\r\n",
                    }
                };
                recipients.clear();
                sender = false;
                result
            }
            "RSET" => {
                recipients.clear();
                sender = false;
                "250 Reset\r\n"
            }
            "NOOP" => "250 OK\r\n",
            "QUIT" => {
                reply(io, "221 Goodbye\r\n").await?;
                break;
            }
            _ => "503 Command unavailable\r\n",
        };
        reply(io, response).await?;
    }
    Ok(())
}

fn contains_uid(set: &str, uid: u32, last: u32) -> bool {
    let number = |value: &str| {
        if value == "*" {
            Some(last)
        } else {
            value.parse().ok()
        }
    };
    set.split(',').any(|part| {
        if let Some((start, end)) = part.split_once(':') {
            if end == "*" && start.parse::<u32>().is_ok_and(|start| start > last) {
                return false;
            }
            return number(start)
                .zip(number(end))
                .is_some_and(|(start, end)| (start.min(end)..=start.max(end)).contains(&uid));
        }
        number(part) == Some(uid)
    })
}

async fn serve_imap(io: &mut BufStream<TcpStream>, api: &Api, secret: &str) -> Result<()> {
    reply(io, "* OK [CAPABILITY IMAP4rev1 IDLE] WebIMAP bridge\r\n").await?;
    let mut input = String::new();
    let mut authenticated = false;
    let mut selected = false;
    let mut selected_uid = 0;
    let mut deleted = BTreeSet::new();
    while line(io, &mut input).await? {
        let mut parts = input.trim_end().splitn(3, ' ');
        let (Some(tag), Some(command)) = (parts.next(), parts.next()) else {
            break;
        };
        let args = parts.next().unwrap_or("");
        let upper = command.to_ascii_uppercase();
        let operation: Result<&str> = async {
            match upper.as_str() {
                "CAPABILITY" => reply(io, "* CAPABILITY IMAP4rev1 IDLE\r\n").await?,
                "LOGIN" => {
                    authenticated = args.split_whitespace().last().map(|word| word.trim_matches('"')) == Some(secret);
                    if !authenticated { return Ok("NO Authentication failed"); }
                }
                "LOGOUT" => reply(io, "* BYE Logout\r\n").await?,
                _ if !authenticated => return Ok("NO Authentication required"),
                "LIST" | "LSUB" => reply(io, "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n").await?,
                "SELECT" | "EXAMINE" if args.trim_matches('"').eq_ignore_ascii_case("INBOX") => {
                    let messages = api.messages(0).await?;
                    let next = messages.last().map_or(1, |message| message.uid.saturating_add(1));
                    reply(io, &format!("* FLAGS (\\Seen \\Deleted)\r\n* {} EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 1] UIDs valid\r\n* OK [UIDNEXT {next}] Next UID\r\n", messages.len())).await?;
                    selected = true;
                    selected_uid = next.saturating_sub(1);
                    return Ok("OK [READ-WRITE] Selected");
                }
                "IDLE" if selected => {
                    reply(io, "+ idling\r\n").await?;
                    let mut done = Vec::new();
                    let mut poll = tokio::time::interval(Duration::from_secs(2));
                    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    loop {
                        tokio::select! {
                            command = io.read_until(b'\n', &mut done) => {
                                if command? == 0 || !done.eq_ignore_ascii_case(b"DONE\r\n") {
                                    return Err("invalid IMAP IDLE termination".into());
                                }
                                break;
                            }
                            _ = poll.tick() => {
                                let messages = api.messages(selected_uid).await?;
                                if let Some(latest) = messages.last() {
                                    selected_uid = latest.uid;
                                    let count = api.messages(0).await?.len();
                                    reply(io, &format!("* {count} EXISTS\r\n")).await?;
                                }
                            }
                        }
                    }
                }
                "UID" if selected => {
                    let mut args = args.splitn(3, ' ');
                    let action = args.next().unwrap_or("").to_ascii_uppercase();
                    let set = args.next().unwrap_or("");
                    let attributes = args.next().unwrap_or("");
                    match action.as_str() {
                        "FETCH" => {
                            let messages = api.messages(0).await?;
                            let last = messages.last().map_or(0, |message| message.uid);
                            // Delta Chat polls with n:*; an empty tail must stay empty.
                            let attributes = attributes.to_ascii_uppercase();
                            for (index, message) in messages.iter().enumerate() {
                                if !contains_uid(set, message.uid, last) { continue; }
                                let full = attributes.contains("BODY.PEEK[]");
                                let section = attributes.split_once("BODY.PEEK[").and_then(|(_, rest)| rest.split_once(']').map(|(section, _)| section));
                                if let Some(section) = section {
                                    let body = api.fetch(message.uid).await?;
                                    let headers = body.find("\r\n\r\n").map(|pos| &body[..pos + 4])
                                        .or_else(|| body.find("\n\n").map(|pos| &body[..pos + 2]))
                                        .unwrap_or(body.as_str());
                                    let data = if full { body.as_str() } else { headers };
                                    reply(io, &format!("* {} FETCH (UID {} RFC822.SIZE {} FLAGS () BODY[{section}] {{{}}}\r\n{data})\r\n", index + 1, message.uid, message.size, data.len())).await?;
                                } else {
                                    reply(io, &format!("* {} FETCH (UID {} RFC822.SIZE {} FLAGS ())\r\n", index + 1, message.uid, message.size)).await?;
                                }
                            }
                        }
                        "STORE" if attributes.to_ascii_uppercase().contains("\\DELETED") => {
                            let messages = api.messages(0).await?;
                            let last = messages.last().map_or(0, |message| message.uid);
                            for message in messages.iter().filter(|message| contains_uid(set, message.uid, last)) {
                                if attributes.starts_with('-') { deleted.remove(&message.uid); }
                                else { deleted.insert(message.uid); }
                            }
                        }
                        "STORE" => {}
                        _ => return Ok("NO UID command unsupported"),
                    }
                }
                "EXPUNGE" | "CLOSE" if selected => {
                    let messages = api.messages(0).await?;
                    for (index, message) in messages.iter().enumerate().rev() {
                        if deleted.contains(&message.uid) {
                            api.delete(message.uid).await?;
                            deleted.remove(&message.uid);
                            if upper == "EXPUNGE" {
                                reply(io, &format!("* {} EXPUNGE\r\n", index + 1)).await?;
                            }
                        }
                    }
                    if upper == "CLOSE" { selected = false; }
                }
                "NOOP" | "CHECK" => {}
                _ => return Ok("NO Command or mailbox unsupported"),
            }
            Ok("OK Completed")
        }.await;
        reply(
            io,
            &format!(
                "{tag} {}\r\n",
                operation.unwrap_or("NO WebIMAP request failed")
            ),
        )
        .await?;
        if upper == "LOGOUT" {
            break;
        }
    }
    Ok(())
}

async fn listener(port: Option<u16>) -> Result<Option<TcpListener>> {
    match port {
        Some(port) => Ok(Some(TcpListener::bind((LOOPBACK, port)).await?)),
        None => Ok(None),
    }
}

pub(crate) async fn open(context: &Context) -> Result<Option<Bridge>> {
    let Some(config) = context.get_ui_config(CONFIG).await? else {
        return Ok(None);
    };
    let config: Settings = serde_json::from_str(&config)?;
    let Some(login) = context.list_transports().await?.into_iter().find(|login| {
        login.addr == config.address
            && config
                .imap
                .is_none_or(|port| login.imap.server == LOOPBACK && login.imap.port == port)
            && config
                .smtp
                .is_none_or(|port| login.smtp.server == LOOPBACK && login.smtp.port == port)
    }) else {
        // Setup had not yet switched the core transport when the process exited.
        context.set_ui_config(CONFIG, None).await?;
        return Ok(None);
    };
    if context.get_config_bool(Config::ProxyEnabled).await? {
        return Err("disable the account proxy before using web transport".into());
    }
    let api = Api::new(
        Url::parse(&config.origin)?,
        config.address,
        config.password,
        config.skip_tls_verification,
    )?;
    let imap = listener(config.imap).await?;
    let smtp = listener(config.smtp).await?;
    let mut bridge = Bridge(Vec::new());
    if let Some(socket) = imap {
        bridge
            .0
            .push(serve(socket, api.clone(), login.imap.password, true));
    }
    if let Some(socket) = smtp {
        bridge
            .0
            .push(serve(socket, api, login.smtp.password, false));
    }
    Ok(Some(bridge))
}

pub(crate) async fn configured(context: &Context) -> Result<bool> {
    Ok(context.get_ui_config(CONFIG).await?.is_some())
}

pub(crate) fn requested(args: &Args) -> bool {
    args.option("--use-webimap").is_some() || args.option("--use-websmtp").is_some()
}

#[derive(Deserialize)]
struct Registration {
    email: String,
    password: String,
    dclogin_url: Option<String>,
}

pub(crate) async fn configure(context: &Context, args: &Args) -> Result<()> {
    if configured(context).await? {
        return Err("web transport is already configured for this account".into());
    }
    if context.get_config_bool(Config::ProxyEnabled).await? {
        return Err("web transport cannot be combined with an account proxy".into());
    }
    let origin = crate::handlers::init::server_url(
        args.option("--server")
            .ok_or("web transport requires --server")?,
    )?;
    let receive_web = args.option("--use-webimap").is_some();
    let send_web = args.option("--use-websmtp").is_some();
    let security = crate::handlers::init::mail_security_options(args)?;
    let probe = Api::new(
        origin.clone(),
        String::new(),
        String::new(),
        security.skip_tls_verification,
    )?;
    if receive_web {
        let status = probe
            .request(reqwest::Method::GET, "/webimap/mailboxes")
            .send()
            .await?
            .status();
        if status != StatusCode::UNAUTHORIZED {
            return Err(format!("WebIMAP capability check returned HTTP {status}").into());
        }
    }
    if send_web {
        let status = probe.send(&[], "").await?;
        if status != StatusCode::UNAUTHORIZED {
            return Err(format!("WebSMTP capability check returned HTTP {status}").into());
        }
    }
    let mut transports = context.list_transports().await?;
    if transports.len() > 1 {
        return Err("web transport setup requires a single relay account".into());
    }
    let (login, password) = if let Some(mut login) = transports.pop() {
        // Bind credential forwarding to the relay already configured on this account.
        let host = origin
            .host_str()
            .unwrap_or_default()
            .trim_matches(['[', ']']);
        let domain = login
            .addr
            .rsplit_once('@')
            .map(|(_, domain)| domain.trim_matches(['[', ']']));
        if !domain.is_some_and(|domain| domain.eq_ignore_ascii_case(host)) {
            return Err("web transport server must match the account address domain".into());
        }
        security.apply_to_login(&mut login, false);
        let password = login.imap.password.clone();
        (login, password)
    } else {
        register(context, &probe, security)
            .await?
            .ok_or("web transport requires a relay that supports HTTPS /new")?
    };
    configure_login(
        context,
        origin,
        login,
        password,
        receive_web,
        send_web,
        security.skip_tls_verification,
        false,
    )
    .await
}

async fn register(
    context: &Context,
    api: &Api,
    security: MailSecurityOptions,
) -> Result<Option<(EnteredLoginParam, String)>> {
    let response = api.request(reqwest::Method::POST, "/new").send().await?;
    if matches!(
        response.status(),
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED
    ) {
        return Ok(None);
    }
    let account: Registration = response
        .error_for_status()?
        .json()
        .await
        .map_err(|_| "invalid relay registration response")?;
    if account.email.is_empty() || account.password.is_empty() {
        return Err("relay registration returned incomplete credentials".into());
    }
    let mut login = EnteredLoginParam {
        addr: account.email,
        ..Default::default()
    };
    login.imap.password = account.password.clone();
    if let Some(link) = account.dclogin_url
        && let Ok(Qr::Login {
            address,
            options:
                LoginOptions::V1 {
                    imap_host,
                    imap_port,
                    imap_username,
                    imap_password,
                    imap_security,
                    smtp_host,
                    smtp_port,
                    smtp_username,
                    smtp_password,
                    smtp_security,
                    ..
                },
        }) = check_qr(context, &link).await
        && login.addr.eq_ignore_ascii_case(&address)
    {
        login.imap.server = imap_host.unwrap_or_default();
        login.imap.port = imap_port.unwrap_or_default();
        login.imap.user = imap_username.unwrap_or_default();
        login.imap.password = imap_password.unwrap_or_else(|| account.password.clone());
        login.imap.security = imap_security.unwrap_or_default();
        login.smtp.server = smtp_host.unwrap_or_default();
        login.smtp.port = smtp_port.unwrap_or_default();
        login.smtp.user = smtp_username.unwrap_or_default();
        login.smtp.password = smtp_password.unwrap_or_default();
        login.smtp.security = smtp_security.unwrap_or_default();
    }
    security.apply_to_login(&mut login, true);
    Ok(Some((login, account.password)))
}

#[allow(clippy::too_many_arguments)]
async fn configure_login(
    context: &Context,
    origin: Url,
    mut login: EnteredLoginParam,
    password: String,
    receive_web: bool,
    send_web: bool,
    skip_tls_verification: bool,
    automatic: bool,
) -> Result<()> {
    let api = Api::new(
        origin.clone(),
        login.addr.clone(),
        password.clone(),
        skip_tls_verification,
    )?;
    let imap = if receive_web {
        api.request(reqwest::Method::GET, "/webimap/mailboxes")
            .send()
            .await?
            .error_for_status()
            .map_err(|error| format!("WebIMAP unavailable: {error}"))?;
        listener(Some(0)).await?
    } else {
        None
    };
    let smtp = if send_web {
        // An authenticated, empty recipient list is explicitly rejected without submitting mail.
        if api.send(&[], "").await? != StatusCode::BAD_REQUEST {
            return Err("WebSMTP capability check failed".into());
        }
        listener(Some(0)).await?
    } else {
        None
    };
    let mut config = Settings {
        origin: origin.into(),
        address: login.addr.clone(),
        password: password.clone(),
        imap: None,
        smtp: None,
        skip_tls_verification,
    };
    let secret = uuid::Uuid::new_v4().simple().to_string();
    let mut bridge = Bridge(Vec::new());
    if let Some(socket) = imap {
        let port = socket.local_addr()?.port();
        config.imap = Some(port);
        login.imap.server = LOOPBACK.into();
        login.imap.port = port;
        login.imap.security = Socket::Plain;
        login.imap.folder = "INBOX".into();
        login.imap.password = secret.clone();
        bridge
            .0
            .push(serve(socket, api.clone(), secret.clone(), true));
    }
    if let Some(socket) = smtp {
        let port = socket.local_addr()?.port();
        config.smtp = Some(port);
        login.smtp.server = LOOPBACK.into();
        login.smtp.port = port;
        login.smtp.security = Socket::Plain;
        login.smtp.password = secret.clone();
        bridge.0.push(serve(socket, api, secret, false));
    } else if login.smtp.password.is_empty() {
        login.smtp.password = password.clone();
    }
    context
        .set_ui_config(CONFIG, Some(&serde_json::to_string(&config)?))
        .await?;
    let result = if automatic {
        try_login(context, &mut login).await
    } else {
        context
            .add_or_update_transport(&mut login)
            .await
            .map_err(Into::into)
    };
    context.stop_io().await;
    if result.is_err() {
        context.set_ui_config(CONFIG, None).await?;
    }
    result?;
    Ok(())
}

async fn try_login(context: &Context, login: &mut EnteredLoginParam) -> Result<()> {
    let mut operation = std::pin::pin!(context.add_or_update_transport(login));
    tokio::select! {
        result = &mut operation => result.map_err(Into::into),
        _ = tokio::time::sleep(Duration::from_secs(15)) => {
            // Let core release its configure lock before testing the next candidate.
            context.stop_ongoing().await;
            match operation.await {
                Ok(()) => Ok(()),
                Err(_) => Err("connection attempt timed out".into()),
            }
        }
    }
}

pub(crate) async fn configure_auto(
    context: &Context,
    server: &str,
    security: MailSecurityOptions,
) -> Result<&'static str> {
    if configured(context).await? {
        return Ok("existing web transport");
    }
    if context.get_config_bool(Config::ProxyEnabled).await? {
        return Err("disable the account proxy before using automatic transport selection".into());
    }
    let origin = crate::handlers::init::server_url(server)?;
    let mut transports = context.list_transports().await?;
    if transports.len() > 1 {
        return Err("automatic transport selection requires a single relay account".into());
    }
    let (login, password) = if let Some(mut login) = transports.pop() {
        let host = origin
            .host_str()
            .unwrap_or_default()
            .trim_matches(['[', ']']);
        let domain = login
            .addr
            .rsplit_once('@')
            .map(|(_, domain)| domain.trim_matches(['[', ']']));
        if !domain.is_some_and(|domain| domain.eq_ignore_ascii_case(host)) {
            return Err("automatic transport server must match the account address domain".into());
        }
        security.apply_to_login(&mut login, false);
        let password = login.imap.password.clone();
        (login, password)
    } else {
        let api = Api::new(
            origin.clone(),
            String::new(),
            String::new(),
            security.skip_tls_verification,
        )?;
        let Some(credentials) = register(context, &api, security).await? else {
            let qr = format!(
                "DCACCOUNT:{}",
                origin.host_str().ok_or("missing server hostname")?
            );
            context.init_transports(Some(&qr)).await?;
            return Ok("native IMAP + SMTP");
        };
        credentials
    };

    let native = try_login(context, &mut login.clone()).await;
    context.stop_io().await;
    if native.is_ok() {
        return Ok("native IMAP + SMTP");
    }
    let mut failures = vec![("native IMAP + SMTP", native.unwrap_err())];
    for (description, receive_web, send_web) in [
        ("WebIMAP + native SMTP", true, false),
        ("native IMAP + WebSMTP", false, true),
        ("WebIMAP + WebSMTP", true, true),
    ] {
        match configure_login(
            context,
            origin.clone(),
            login.clone(),
            password.clone(),
            receive_web,
            send_web,
            security.skip_tls_verification,
            true,
        )
        .await
        {
            Ok(()) => return Ok(description),
            Err(error) => failures.push((description, error)),
        }
    }
    let details = failures
        .into_iter()
        .map(|(mode, error)| format!("{mode}: {error}"))
        .collect::<Vec<_>>()
        .join("\n");
    Err(format!("no usable transport configuration found:\n{details}").into())
}
