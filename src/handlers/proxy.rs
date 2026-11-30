use crate::{
    Result,
    cli::Args,
    help::CommandHelp,
    output::{self, Value},
};
use deltachat::{
    config::Config,
    context::Context,
    qr::{Qr, check_qr},
};

pub(crate) const ADD_HELP: CommandHelp = CommandHelp {
    name: "proxy-add",
    arguments: "URL",
    description: "Save an HTTP CONNECT, HTTPS CONNECT, SOCKS5, or Shadowsocks proxy. Run proxy-use to enable it.",
    options: "",
    example: "proxy-add socks5://proxy.example.org:1080 --account work\n\n  ./sigma proxy-add http://proxy.example.org:8080 --account work\n  ./sigma proxy-add \"$SHADOWSOCKS_URL\" --account work\n  ./sigma proxy-list --account work",
    summary: "Save a proxy for this account",
};
pub(crate) const USE_HELP: CommandHelp = CommandHelp {
    name: "proxy-use",
    arguments: "INDEX",
    description: "Select a saved proxy by its current proxy-list index and enable it.",
    options: "",
    example: "proxy-use 1\n\n  # Use an index from proxy-list for the same account\n  ./sigma proxy-list --account work\n  ./sigma proxy-use 2 --account work",
    summary: "Select and enable a saved proxy",
};
pub(crate) const LIST_HELP: CommandHelp = CommandHelp {
    name: "proxy-list",
    arguments: "",
    description: "List saved proxy endpoints and show the active selection.",
    options: "",
    example: "proxy-list --json",
    summary: "List saved proxies",
};
pub(crate) const OFF_HELP: CommandHelp = CommandHelp {
    name: "proxy-off",
    arguments: "",
    description: "Disable proxy use and retain saved proxies for this account.",
    options: "",
    example: "proxy-off",
    summary: "Disable proxy use",
};

async fn saved(context: &Context) -> Result<Vec<String>> {
    Ok(context
        .get_config(Config::ProxyUrl)
        .await?
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

async fn parse(context: &Context, url: &str) -> Result<(String, String, u16)> {
    if url.chars().any(char::is_whitespace) {
        return Err("invalid proxy URL".into());
    }
    if let Ok(mut parsed) = reqwest::Url::parse(url) {
        if parsed.scheme() == "socks5h" {
            parsed
                .set_scheme("socks5")
                .map_err(|_| "invalid SOCKS5 proxy URL")?;
        }
        if matches!(parsed.scheme(), "http" | "https" | "socks5") {
            if !matches!(parsed.path(), "" | "/") || parsed.query().is_some() {
                return Err("proxy URL must contain only credentials, host, and port".into());
            }
            let host = parsed
                .host_str()
                .ok_or("proxy URL is missing a host")?
                .to_owned();
            let port = parsed.port_or_known_default().unwrap_or(1080);
            if port == 0 {
                return Err("proxy port must be greater than zero".into());
            }
            parsed.set_fragment(None);
            return Ok((parsed.into(), host, port));
        }
    }
    match check_qr(context, url).await {
        Ok(Qr::Proxy { url, host, port }) => Ok((url, host, port)),
        _ => Err("invalid or unsupported proxy URL".into()),
    }
}

pub(crate) async fn add(context: &Context, url: &str, activate: bool) -> Result<()> {
    if activate && crate::web_transport::configured(context).await? {
        return Err("web transport cannot be combined with an account proxy".into());
    }
    let url = url.trim().split('#').next().unwrap_or_default();
    let (url, _, _) = parse(context, url).await?;
    let mut proxies = saved(context).await?;
    if let Some(index) = proxies.iter().position(|saved| *saved == url) {
        if activate {
            proxies.remove(index);
        } else {
            return Ok(());
        }
    }
    if activate {
        proxies.insert(0, url);
    } else {
        proxies.push(url);
    }
    context
        .set_config(Config::ProxyUrl, Some(&proxies.join("\n")))
        .await?;
    if activate {
        context.set_config_bool(Config::ProxyEnabled, true).await?;
    }
    Ok(())
}

pub(crate) async fn handle(context: &Context, args: &Args) -> Result<()> {
    match args.command.as_str() {
        "proxy-add" => add(context, &args.positional[0], false).await?,
        "proxy-use" => {
            if crate::web_transport::configured(context).await? {
                return Err("web transport cannot be combined with an account proxy".into());
            }
            let mut proxies = saved(context).await?;
            let index = args.positional[0]
                .parse::<usize>()
                .ok()
                .and_then(|index| index.checked_sub(1))
                .filter(|&index| index < proxies.len())
                .ok_or("choose a valid index from proxy-list")?;
            let selected = proxies.remove(index);
            proxies.insert(0, selected);
            context
                .set_config(Config::ProxyUrl, Some(&proxies.join("\n")))
                .await?;
            context.set_config_bool(Config::ProxyEnabled, true).await?;
        }
        "proxy-off" => context.set_config_bool(Config::ProxyEnabled, false).await?,
        _ => {}
    }
    let enabled = context.get_config_bool(Config::ProxyEnabled).await?;
    let mut entries = Vec::new();
    let mut human = vec![
        if enabled {
            "Proxy enabled"
        } else {
            "Proxy disabled"
        }
        .to_owned(),
    ];
    for (index, url) in saved(context).await?.iter().enumerate() {
        let endpoint = match parse(context, url).await {
            Ok((url, host, port)) => {
                let scheme = url.split_once("://").map_or("proxy", |(scheme, _)| scheme);
                format!("{scheme}://{host}:{port}")
            }
            Err(_) => "(invalid saved proxy)".to_owned(),
        };
        let active = enabled && index == 0;
        let index = index + 1;
        human.push(format!(
            "{index}. {endpoint}{}",
            if active { " (active)" } else { "" }
        ));
        entries.push(Value::Object(vec![
            ("index".into(), Value::Number(index as i64)),
            ("endpoint".into(), endpoint.into()),
            ("active".into(), active.into()),
        ]));
    }
    output::record(
        "proxies",
        vec![
            ("enabled", enabled.into()),
            ("proxies", Value::Array(entries)),
        ],
        &human.join("\n"),
    );
    Ok(())
}
