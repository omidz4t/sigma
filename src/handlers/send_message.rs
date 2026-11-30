use crate::Result;
use crate::cli::Args;
use crate::help::CommandHelp;
use crate::shared::{ensure_configured, send_to_target};
use deltachat::context::Context;
use deltachat::message::Message;

pub(crate) const HELP: CommandHelp = CommandHelp {
    name: "send-message",
    arguments: "TARGET TEXT",
    description: "Send text to a contact ID, a saved contact alias, or a full contact invitation. Use --chat with the sending account’s local ID for a direct chat, group, or channel you own, or with a saved group alias. Find contact IDs with contacts and chat IDs with chats. When using an invitation, keep the inviter online while Sigma completes SecureJoin.",
    options: "  --chat             TARGET is a local chat ID or saved group alias\n  --alias NAME       Save a contact alias when sending to a full invitation\n  --timeout SECONDS  Wait limit in seconds (default: 120)\n",
    example: "send-message 10 \"Hello!\"\n  # 10 is a contact ID from ./sigma contacts\n\n  # Use a saved contact alias\n  ./sigma send-message teammate \"Hello again!\"\n\n  # Use the full contact invitation with the inviter online\n  ./sigma send-message \"$CONTACT_INVITE\" \"Hello from Sigma!\"\n\n  # Send to a group using its local chat ID from ./sigma chats\n  ./sigma send-message 12 \"Hello, team!\" --chat\n\n  # Send to a group saved as team with join-group or create-group --alias\n  ./sigma send-message team \"Hello, team!\" --chat\n\n  # Save a contact alias when sending through an invitation\n  ./sigma send-message \"$CONTACT_INVITE\" \"Hello!\" --alias teammate\n\n  # Post to a broadcast channel you own using its local chat ID\n  ./sigma send-message 15 \"Release notes are ready.\" --chat",
    summary: "Send to a contact ID, alias, or secure-join invitation",
};

pub(crate) async fn handle(context: &Context, args: &Args) -> Result<()> {
    ensure_configured(context).await?;
    let message = Message::new_text(args.positional[1].clone());
    send_to_target(context, args, message).await?;
    Ok(())
}
