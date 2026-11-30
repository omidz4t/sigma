use crate::{Result, cli::Args, help::CommandHelp};
use deltachat::context::Context;

pub(crate) const HELP: CommandHelp = CommandHelp {
    name: "join-group",
    arguments: "[ALIAS] INVITATION",
    description: "Join a full group invitation and print the resulting local chat ID after the handshake. Keep the inviter online. If you already joined, list groups with chats and use the group’s local chat ID, which can differ between accounts. Save an alias to use in place of the ID.",
    options: "  --alias NAME       Save an account-local group alias\n  --timeout SECONDS  Handshake wait (default: 120)\n",
    example: "join-group \"$GROUP_INVITE\" --account my-bot\n  # The command prints the local group ID after joining.\n\n  # Already in the group? Find its local ID and use --chat.\n  ./sigma chats --account my-bot\n  ./sigma send-message 12 \"Hello, team!\" --chat --account my-bot\n\n  # Save an alias when joining and use it on the same account.\n  ./sigma join-group \"$GROUP_INVITE\" --alias team --account my-bot\n  ./sigma send-message team \"Hello, team!\" --chat --account my-bot",
    summary: "Join a full group invitation and print the resulting local chat ID after the handshake",
};

pub(crate) async fn handle(context: &Context, args: &Args) -> Result<()> {
    let alias = args
        .option("--alias")
        .or_else(|| (args.positional.len() == 2).then(|| args.positional[0].as_str()));
    if let Some(alias) = alias {
        crate::aliases::ensure_group_available(context, alias).await?;
    }
    let (_, id) = crate::shared::join_invitation(
        context,
        args.positional.last().ok_or("missing group invitation")?,
        args.option("--timeout"),
        "group",
    )
    .await?;
    if let Some(alias) = alias {
        crate::aliases::save_group(context, alias, id).await?;
    }
    crate::output::record(
        "joined",
        vec![("chat_id", id.to_u32().into())],
        &id.to_u32().to_string(),
    );
    Ok(())
}
