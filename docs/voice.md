# Voice messages

Send an existing local recording as a voice message using chatmail core's `Voice` message type:

```sh
./sigma send-voice CONTACT_ID ./recording.ogg --duration 3500
./sigma send-voice CHAT_ID ./recording.ogg --chat --duration 3500
./sigma send-voice 'https://i.delta.chat/#FULL_INVITATION' ./recording.ogg
```

Contact IDs, secure-join invitations, and existing chat/group/channel IDs follow the same rules as `send-file` and `send-photo`. `--chat` selects a chat ID. Sending to incoming read-only channels is rejected through core. Account storage defaults to `~/.config/sigma`; override it with `--data-path`.

`--duration` is optional metadata in milliseconds, from 0 to 2147483647; 0 or omission means unknown. The send command does not measure duration, record your microphone, transcribe, validate codecs, or convert audio. Supply an actual recording in a format supported by your recipients. Empty files are rejected. `--caption` optionally supplies message text, whose presentation depends on the receiving client. Use `send-file` for a regular file attachment.

```sh
./sigma send-voice 10 ./recording.ogg --duration 3500 --caption 'Voice note' --json
./sigma send-voice --help
```

The JSON send result contains `message_id` and `chat_id`. `read-messages --json` and `listen --json` show `viewtype: "Voice"`, attachment details and `duration_ms`. A successful send means SMTP submission; playback needs to be checked in the receiving app. Failed submissions may remain queued; run `listen` before retrying.

`tests/fixtures/voice-tone.wav` is a one-second synthetic test tone, not a speech recording. It is used to verify voice-message type, unchanged audio bytes, and duration metadata through core without adding audio dependencies.

## Incoming voice notes for agents

Authorized voice notes and audio attachments reach the same persistent provider conversation as typed messages. Sigma marks accepted turns seen and shows 🔄 while processing. It clears that reaction at the end without overwriting a reaction chosen by the agent.

Voice-note transcription is handled by the configured provider using its available audio tools. Sigma does not bundle speech recognition. If the provider cannot transcribe a recording, Sigma reacts with ❌. Voice-note transcription is separate from [experimental live calls](agent-calls.md).

## TODO: native voice transcription bundles

- [ ] Package native whisper.cpp and a minimal FFmpeg build with Sigma so voice transcription can run without Docker. Deferred for later; no native transcription bundle is currently included.
- [ ] Produce separate bundles for supported Windows, macOS, and Linux CPU architectures, and verify transcription on each platform.
- [ ] Decide whether to include the multilingual Whisper base model (approximately 142 MiB) or download it separately during setup with checksum verification.
- [ ] Measure compressed download and installed sizes from actual release builds. Preliminary, unverified estimates are 150–250 MB per CPU-only bundle including the model, or 30–100 MB with a separate model download. These are planning estimates, not release size guarantees.
- [ ] Review redistribution licenses, include required notices, and preserve input limits, timeouts, and temporary-file cleanup in the native implementation.
