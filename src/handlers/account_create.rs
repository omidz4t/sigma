use crate::{Result, cli::Args, help::CommandHelp};
pub(crate) const HELP: CommandHelp = CommandHelp {
    name: "account-create",
    arguments: "NAME",
    description: "Create and provision a new named account. Existing names are refused; retry partial provisioning with init --account NAME. Does not change the default account.",
    options: "  --name TEXT              Display name (default: Sigma)\n  --profile-photo PATH     Local profile image\n  --proxy URL              Use a proxy during setup and future connections\n  --auto                   Try native and web transports in order (requires --server)\n  --use-webimap            Receive through Madmail WebIMAP\n  --use-websmtp            Submit through Madmail WebSMTP\n  --skip-tls-verification  Skip TLS certificate checks for --server setup and web transport\n  --imap-security MODE     Set native IMAP security: automatic, ssl, starttls, plain\n  --smtp-security MODE     Set native SMTP security: automatic, ssl, starttls, plain\n  --server HOST            Provision on a specific Madmail or chatmail server\n  --account-qr QR          Optional provisioning QR\n",
    example: "account-create codex-bot --name Codex\n\n  # Create a named account on a specific relay\n  ./sigma account-create work --server relay.example.org --auto\n  ./sigma status --account work\n\n  # Force WebIMAP and WebSMTP\n  ./sigma account-create web-bot --server relay.example.org --use-webimap --use-websmtp\n\n  # Configure WebIMAP with explicit SMTP security on a self-signed relay\n  ./sigma account-create lab-bot --server relay.example.org --use-webimap --smtp-security ssl --skip-tls-verification\n\n  # Provision through a SOCKS5 proxy\n  ./sigma account-create proxy-bot --server relay.example.org --proxy socks5://proxy.example.org:1080",
    summary: "Create a new named account",
};
pub(crate) async fn handle(args: &Args) -> Result<()> {
    crate::accounts::manage(args).await
}
