use crate::Result;
use crate::cli::Args;
use crate::help::CommandHelp;
use deltachat::config::Config;
use deltachat::context::Context;
use deltachat::login_param::{EnteredCertificateChecks, EnteredLoginParam};
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use std::time::Duration;

pub(crate) const HELP: CommandHelp = CommandHelp {
    name: "init",
    arguments: "",
    description: "Create a persistent bot identity and provision a chatmail account. Requires network access. Repeating init retains the identity and configured transport.",
    options: "  --name NAME                   Set display name (default: Sigma)\n  --profile-photo PATH          Set profile photo from a local image\n  --profile-photo-address PATH  Set profile photo (default: right-facing Sigma logo)\n  --proxy URL           Use a proxy during setup and future connections\n  --auto               Try native and web transports in order (requires --server)\n  --use-webimap         Receive through Madmail WebIMAP\n  --use-websmtp         Submit through Madmail WebSMTP\n  --server HOST                 Provision on a specific Madmail or chatmail server\n  --account-qr QR               Use a DCACCOUNT:/DCLOGIN: provisioning QR\n",
    example: "init --name \"My bot\" --data-path ./bot-data\n\n  # Use a specific relay and let Sigma find a working transport\n  ./sigma init --server relay.example.org --auto --data-path ./bot-auto\n\n  # Use the relay’s web endpoints when mail ports are blocked\n  ./sigma init --server relay.example.org --use-webimap --use-websmtp --data-path ./bot-web\n\n  # Use an HTTP CONNECT proxy during setup and future connections\n  ./sigma init --server relay.example.org --proxy http://proxy.example.org:8080 --data-path ./bot-proxy\n\n  # Retry provisioning a named account using the provider’s QR\n  ./sigma init --account work --account-qr \"$ACCOUNT_QR\"",
    summary: "Create a bot identity and provision a chatmail account",
};

pub(crate) async fn configure_profile(
    context: &Context,
    args: &Args,
    path: &std::path::Path,
) -> Result<()> {
    let new_account = !context.is_configured().await?;
    if new_account && context.get_config(Config::Displayname).await?.is_none() {
        context
            .set_config(Config::Displayname, Some("Sigma"))
            .await?;
    }
    if let Some(name) = args.option("--name") {
        context.set_config(Config::Displayname, Some(name)).await?;
    }
    if let Some(photo) = args
        .option("--profile-photo")
        .or_else(|| args.option("--profile-photo-address"))
    {
        let photo = std::fs::canonicalize(photo)?;
        context
            .set_config(
                Config::Selfavatar,
                Some(photo.to_str().ok_or("photo path must be UTF-8")?),
            )
            .await?;
    } else if new_account && context.get_config(Config::Selfavatar).await?.is_none() {
        // Embed the public branding asset so installed binaries need no checkout.
        let photo = path.join("sigma-default-avatar.png");
        std::fs::write(
            &photo,
            include_bytes!("../../landing/static/assets/logo/moai-right-far.png"),
        )?;
        let photo = std::fs::canonicalize(photo)?;
        context
            .set_config(
                Config::Selfavatar,
                Some(photo.to_str().ok_or("photo path must be UTF-8")?),
            )
            .await?;
    }
    Ok(())
}

pub(crate) fn server_url(server: &str) -> Result<Url> {
    let invalid = "--server expects a hostname, IP address, or HTTP(S) origin";
    let authority = server
        .strip_prefix("https://")
        .or_else(|| server.strip_prefix("http://"))
        .unwrap_or(server);
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    if authority.is_empty()
        || authority.contains(['/', '\\', '@', '?', '#', '%'])
        || authority.chars().any(char::is_whitespace)
    {
        return Err(invalid.into());
    }
    Url::parse(&format!("https://{authority}")).map_err(|_| invalid.into())
}

#[derive(Deserialize)]
struct NewAccount {
    email: String,
    password: String,
    dclogin_url: Option<String>,
}

async fn provision_server(context: &Context, server: &str) -> Result<()> {
    if context.is_configured().await? {
        return Ok(());
    }

    let url = server_url(server)?;
    if context.get_config_bool(Config::ProxyEnabled).await? {
        let qr = format!("DCACCOUNT:{}", url.join("new")?);
        context.init_transports(Some(&qr)).await?;
        return Ok(());
    }
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .post(url.join("new")?)
        .send()
        .await?;
    match response.status() {
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED => {
            // Core generates chatmail credentials and discovers the relay's mail settings.
            let qr = format!(
                "DCACCOUNT:{}",
                url.host_str().ok_or("missing server hostname")?
            );
            context.init_transports(Some(&qr)).await?;
        }
        status if status.is_success() => {
            let account: NewAccount = response
                .json()
                .await
                .map_err(|_| "server /new returned an invalid account response")?;
            if account.email.is_empty() || account.password.is_empty() {
                return Err("server /new returned incomplete account credentials".into());
            }
            if let Some(link) = account.dclogin_url {
                let mut login_url =
                    Url::parse(&link).map_err(|_| "server /new returned an invalid login URL")?;
                if login_url.scheme() != "dclogin" {
                    return Err("server /new returned an invalid login URL".into());
                }
                let settings: Vec<_> = login_url
                    .query_pairs()
                    .filter(|(key, _)| key != "ic")
                    .map(|(key, value)| (key.into_owned(), value.into_owned()))
                    .collect();
                login_url
                    .query_pairs_mut()
                    .clear()
                    .extend_pairs(settings)
                    .append_pair("ic", "1");
                context.init_transports(Some(login_url.as_str())).await?;
                return Ok(());
            }
            let mut login = EnteredLoginParam {
                addr: account.email,
                certificate_checks: EnteredCertificateChecks::Strict,
                ..Default::default()
            };
            login.imap.password = account.password;
            context.add_or_update_transport(&mut login).await?;
        }
        status => return Err(format!("server /new returned HTTP {}", status.as_u16()).into()),
    }
    Ok(())
}

pub(crate) async fn handle(context: &Context, args: &Args, path: &std::path::Path) -> Result<()> {
    context.set_config(Config::Bot, Some("1")).await?;
    if let Some(url) = args.option("--proxy") {
        super::proxy::add(context, url, true).await?;
    }
    configure_profile(context, args, path).await?;
    let mut transport = None;
    let provisioned = if args.option("--auto").is_some() {
        crate::web_transport::configure_auto(
            context,
            args.option("--server").ok_or("--auto requires --server")?,
        )
        .await
        .map(|selected| transport = Some(selected))
    } else if crate::web_transport::requested(args) {
        crate::web_transport::configure(context, args).await
    } else if let Some(server) = args.option("--server") {
        provision_server(context, server).await
    } else {
        context
            .init_transports(args.option("--account-qr"))
            .await
            .map_err(Into::into)
    };
    context.stop_io().await;
    provisioned?;
    let addresses = context
        .list_transports()
        .await?
        .into_iter()
        .map(|transport| transport.addr)
        .collect::<Vec<_>>();
    let mut human = format!(
        "Account ready in {}\n{}",
        path.display(),
        addresses.join("\n")
    );
    let mut fields = vec![
        ("data_path", path.to_string_lossy().into_owned().into()),
        (
            "addresses",
            crate::output::Value::Array(
                addresses
                    .into_iter()
                    .map(crate::output::Value::from)
                    .collect(),
            ),
        ),
    ];
    if let Some(transport) = transport {
        human.push_str(&format!("\nTransport: {transport}"));
        fields.push(("transport", transport.into()));
    }
    crate::output::record("account_ready", fields, &human);

    Ok(())
}
